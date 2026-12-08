//! Fixed-size USB HID-IO reports for devices that handle complete commands
//! within one report. Transports with fragmentation can use the legacy API.

pub const REPORT_SIZE: usize = 64;
pub type Report = [u8; REPORT_SIZE];

pub const REPORT_DESCRIPTOR: &[u8] = &[
    0x06, 0x1c, 0xff, 0x0a, 0x00, 0x11, 0xa1, 0x01, // HID-IO application
    0x15, 0x00, 0x26, 0xff, 0x00, 0x75, 0x08, 0x95, 0x40, 0x09, 0x01, 0x91,
    0x02, // 64-byte output
    0x09, 0x02, 0x81, 0x02, // 64-byte input
    0xc0,
];

const ID_SIZE: usize = 2;
const HEADER_SIZE: usize = 2;
const DATA_START: usize = HEADER_SIZE + ID_SIZE;

#[derive(Debug, Eq, PartialEq)]
pub enum Request<'a> {
    Sync,
    Command { id: u16, payload: &'a [u8] },
}

impl<'a> Request<'a> {
    pub fn decode(report: &'a [u8]) -> Option<Self> {
        if report.first() == Some(&0x60) {
            return Some(Self::Sync);
        }

        let [0, length, id_low, id_high, ..] = *report else {
            return None;
        };
        let end = HEADER_SIZE + usize::from(length);
        if end > REPORT_SIZE {
            return None;
        }
        Some(Self::Command {
            id: u16::from_le_bytes([id_low, id_high]),
            payload: report.get(DATA_START..end)?,
        })
    }
}

pub fn sync() -> Report {
    let mut report = [0; REPORT_SIZE];
    report[0] = 0x60;
    report
}

pub fn reply(id: u16, ack: bool, prefix: Option<u8>, payload: &[u8]) -> Option<Report> {
    let mut report = [0; REPORT_SIZE];
    let prefix_len = usize::from(prefix.is_some());
    let start = DATA_START + prefix_len;
    if payload.len() > REPORT_SIZE - start {
        return None;
    }
    report[0] = if ack { 0x20 } else { 0x40 };
    report[1] = (ID_SIZE + prefix_len + payload.len()) as u8;
    report[HEADER_SIZE..DATA_START].copy_from_slice(&id.to_le_bytes());
    if let Some(byte) = prefix {
        report[DATA_START] = byte;
    }
    report[start..start + payload.len()].copy_from_slice(payload);
    Some(report)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decodes_sync_and_complete_commands() {
        let sync = sync();
        assert_eq!(Request::decode(&sync), Some(Request::Sync));
        assert_eq!(sync[1..], [0; REPORT_SIZE - 1]);
        assert_eq!(
            Request::decode(&[0, 3, 0x34, 0x12, 0x42, 0xff]),
            Some(Request::Command {
                id: 0x1234,
                payload: &[0x42]
            }),
        );
        let mut full_size = [0xff; REPORT_SIZE];
        full_size[..4].copy_from_slice(&[0, 62, 2, 0]);
        assert_eq!(
            Request::decode(&full_size),
            Some(Request::Command {
                id: 2,
                payload: &[0xff; 60],
            })
        );
    }

    #[test]
    fn rejects_missing_bytes_and_unsupported_packet_types() {
        for invalid in [
            &[][..],
            &[0, 2, 0],
            &[0, 1, 0, 0],
            &[0, 3, 0, 0],
            &[0x20, 2, 0, 0],
            &[0x10, 2, 0, 0],
            &[0, 63, 0, 0],
        ] {
            assert_eq!(Request::decode(invalid), None);
        }
    }

    #[test]
    fn encodes_ack_and_nak_with_capacity_checks() {
        let ack = reply(2, true, None, &[0x41; 60]).unwrap();
        assert_eq!(ack[..4], [0x20, 62, 2, 0]);
        assert_eq!(ack[4..], [0x41; 60]);
        let nak = reply(0x1234, false, Some(4), &[1]).unwrap();
        assert_eq!(nak[..6], [0x40, 4, 0x34, 0x12, 4, 1]);
        assert_eq!(nak[6..], [0; REPORT_SIZE - 6]);
        assert_eq!(reply(2, true, None, &[0; 61]), None);
        assert_eq!(reply(2, true, Some(0), &[0; 60]), None);
    }
}
