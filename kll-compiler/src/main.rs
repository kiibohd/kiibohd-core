use clap::{Args, Parser, Subcommand};
use kll_compiler::emitters::{kiibohd, kllcore};
use kll_compiler::{Filestore, KllGroups, Layouts};
use std::io;
use std::path::PathBuf;

#[derive(Debug, Parser)]
#[clap(author, version, about)]
struct Cli {
    /// Print the parsed configuration and maps.
    #[clap(short, long, global = true)]
    debug: bool,

    /// Load a configuration file before the base map.
    #[clap(long, global = true)]
    config: Vec<PathBuf>,

    /// Load a physical base map.
    #[clap(long, global = true)]
    base: Vec<PathBuf>,

    /// Apply a file to the default layer.
    #[clap(long, global = true)]
    default: Vec<PathBuf>,

    /// Apply a file as a separate partial layer.
    #[clap(short, long, global = true)]
    partial: Vec<PathBuf>,

    #[clap(subcommand)]
    emitter: Emitter,
}

#[derive(Debug, Subcommand)]
enum Emitter {
    /// Generate a keymap header for the C firmware.
    Kiibohd {
        /// File to write.
        #[clap(long, default_value = "generatedKeymap.h")]
        map_output: PathBuf,
    },
    /// Generate Rust tables or a binary image for kll-core.
    KiibohdCore(CoreOutput),
}

#[derive(Debug, Args)]
#[clap(group(clap::ArgGroup::new("output").required(true).multiple(true)))]
struct CoreOutput {
    /// Directory containing the HID usage layouts.
    #[clap(long, default_value = "layouts")]
    layouts: PathBuf,

    /// Generate Rust constants.
    #[clap(long, group = "output")]
    rs_output: Option<PathBuf>,

    /// Generate a KLLB firmware layout image.
    #[clap(long, group = "output")]
    bin_output: Option<PathBuf>,
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args = Cli::parse();
    if args.base.is_empty() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "at least one --base is required",
        )
        .into());
    }
    let partial = &args.partial;
    let mut filestore = Filestore::new();
    for file in args
        .config
        .iter()
        .chain(&args.base)
        .chain(&args.default)
        .chain(partial)
    {
        filestore.load_file(file);
    }
    let groups = KllGroups::new(&filestore, &args.config, &args.base, &args.default, partial);
    if args.debug {
        eprintln!("{groups:#?}");
    }

    match args.emitter {
        Emitter::Kiibohd { map_output } => kiibohd::write(&map_output, &groups),
        Emitter::KiibohdCore(output) => {
            let mut base = groups.basemap();
            let mut variables = groups.config().variables;
            variables.extend(base.variables);
            base.variables = variables;
            let default = groups.defaultmap();
            let partials = partial
                .iter()
                .map(|file| filestore.get_file(file))
                .collect::<Vec<_>>();
            let mut layouts = Layouts::from_dir(output.layouts);
            let layout = layouts.get_layout("base/base.json");
            let mut layers = kllcore::resolve_layers_with_layout(
                &base, &default, &partials, &layout,
            )
            .map_err(|error| io::Error::new(io::ErrorKind::InvalidInput, format!("{error:?}")))?;
            let data = kllcore::KllCoreData::try_new(&mut layers, &mut layouts)?;
            if let Some(path) = output.rs_output {
                data.rust(&path)?;
            }
            if let Some(path) = output.bin_output {
                data.binary(&path)?;
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn native_emitter_accepts_both_outputs_without_c_flags() {
        let cli = Cli::try_parse_from([
            "kll-compiler",
            "--base",
            "base.kll",
            "kiibohd-core",
            "--partial",
            "fn.kll",
            "--rs-output",
            "layout.rs",
            "--bin-output",
            "layout.bin",
        ])
        .unwrap();
        assert_eq!(cli.partial, [PathBuf::from("fn.kll")]);
        let Emitter::KiibohdCore(output) = cli.emitter else {
            panic!("wrong emitter")
        };
        assert_eq!(output.rs_output, Some(PathBuf::from("layout.rs")));
        assert_eq!(output.bin_output, Some(PathBuf::from("layout.bin")));
        assert!(Cli::try_parse_from(["kll-compiler", "kiibohd-core"]).is_err());
    }
}
