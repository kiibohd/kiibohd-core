use clap::{Args, Parser, Subcommand};
use kll_compiler::emitters::{kiibohd, kllcore};
use kll_compiler::{Filestore, KllGroups, Layouts};
use serde_json::json;
use std::path::{Path, PathBuf};
use std::{fs, io};

#[derive(Debug, Parser)]
#[command(author, version, about)]
struct Cli {
    /// Print the parsed configuration and maps.
    #[arg(short, long, global = true)]
    debug: bool,

    /// Load a configuration file before the base map.
    #[arg(long, global = true)]
    config: Vec<PathBuf>,

    /// Load a physical base map.
    #[arg(long, global = true)]
    base: Vec<PathBuf>,

    /// Apply a file to the default layer.
    #[arg(long, global = true)]
    default: Vec<PathBuf>,

    /// Apply a file as a separate partial layer.
    #[arg(short, long, global = true)]
    partial: Vec<PathBuf>,

    #[command(subcommand)]
    emitter: Emitter,
}

#[derive(Debug, Subcommand)]
enum Emitter {
    /// Generate a keymap header for the C firmware.
    Kiibohd {
        /// File to write.
        #[arg(long, default_value = "generatedKeymap.h")]
        map_output: PathBuf,
    },
    /// Generate Rust tables or a binary image for kll-core.
    KiibohdCore(CoreOutput),
    /// Export the compiled native tables as JSON.
    Json {
        /// Directory containing the HID usage layouts.
        #[arg(long, default_value = "layouts")]
        layouts: PathBuf,

        /// File to write.
        #[arg(long)]
        json_output: PathBuf,
    },
    /// Combine the KLL source files into a base and ordered overlay files.
    Kll {
        /// Directory for the regrouped KLL sources.
        #[arg(long)]
        kll_output_dir: PathBuf,
    },
}

#[derive(Debug, Args)]
#[command(group(clap::ArgGroup::new("output").required(true).multiple(true)))]
struct CoreOutput {
    /// Directory containing the HID usage layouts.
    #[arg(long, default_value = "layouts")]
    layouts: PathBuf,

    /// Generate Rust constants.
    #[arg(long, group = "output")]
    rs_output: Option<PathBuf>,

    /// Generate a KLLB firmware layout image.
    #[arg(long, group = "output")]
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
            let data = compile_native(&groups, &filestore, partial, output.layouts)?;
            if let Some(path) = output.rs_output {
                data.rust(&path)?;
            }
            if let Some(path) = output.bin_output {
                data.binary(&path)?;
            }
        }
        Emitter::Json {
            layouts,
            json_output,
        } => {
            let data = compile_native(&groups, &filestore, partial, layouts)?;
            let document = json!({
                "version": 1,
                "trigger_guides": data.trigger_guides,
                "result_guides": data.result_guides,
                "trigger_result_mapping": data.trigger_result_map,
                "layer_lookup": data.raw_layer_lookup,
                "loop_condition_lookup": data.loop_condition_lookup,
                "animation_names": data.animation_names,
            });
            serde_json::to_writer_pretty(fs::File::create(json_output)?, &document)?;
        }
        Emitter::Kll { kll_output_dir } => {
            fs::create_dir_all(&kll_output_dir)?;
            write_kll_group(
                &filestore,
                &kll_output_dir.join("base.kll"),
                args.config.iter().chain(&args.base),
            )?;
            write_kll_group(
                &filestore,
                &kll_output_dir.join("default.kll"),
                &args.default,
            )?;
            for (index, path) in partial.iter().enumerate() {
                let output = kll_output_dir.join(format!("layer-{}.kll", index + 1));
                write_kll_group(&filestore, &output, [path])?;
            }
        }
    }
    Ok(())
}

fn compile_native<'a>(
    groups: &KllGroups<'a>,
    filestore: &'a Filestore,
    partial: &[PathBuf],
    layouts: PathBuf,
) -> io::Result<kllcore::KllCoreData<'a>> {
    let mut base = groups.basemap();
    let config = groups.config();
    let mut variables = config.variables;
    variables.extend(base.variables);
    base.variables = variables;
    let mut animations = config.animations;
    animations.extend(base.animations);
    base.animations = animations;
    let default = groups.defaultmap();
    let partials = partial
        .iter()
        .map(|file| filestore.get_file(file))
        .collect::<Vec<_>>();
    let mut layouts = Layouts::from_dir(layouts);
    let layout = layouts.get_layout("base/base.json");
    let mut layers = kllcore::resolve_layers_with_layout(&base, &default, &partials, &layout)
        .map_err(|error| io::Error::new(io::ErrorKind::InvalidInput, format!("{error:?}")))?;
    kllcore::KllCoreData::try_new(&mut layers, &mut layouts)
}

fn write_kll_group<'a>(
    filestore: &Filestore,
    output: &Path,
    files: impl IntoIterator<Item = &'a PathBuf>,
) -> io::Result<()> {
    let mut source = String::new();
    for file in files {
        let text = filestore
            .source(file)
            .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, file.display().to_string()))?;
        source.push_str(text);
        if !source.ends_with('\n') {
            source.push('\n');
        }
    }
    fs::write(output, source)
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
            "--base",
            "board.kll",
            "kiibohd-core",
            "--partial",
            "fn.kll",
            "--rs-output",
            "layout.rs",
            "--bin-output",
            "layout.bin",
        ])
        .unwrap();
        assert_eq!(
            cli.base,
            [PathBuf::from("base.kll"), PathBuf::from("board.kll")]
        );
        assert_eq!(cli.partial, [PathBuf::from("fn.kll")]);
        let Emitter::KiibohdCore(output) = cli.emitter else {
            panic!("wrong emitter")
        };
        assert_eq!(output.rs_output, Some(PathBuf::from("layout.rs")));
        assert_eq!(output.bin_output, Some(PathBuf::from("layout.bin")));
        assert!(Cli::try_parse_from(["kll-compiler", "kiibohd-core"]).is_err());
    }
}
