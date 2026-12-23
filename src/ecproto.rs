//! ACPI embedded-controller transaction state machine.
//!
//! This is a clean-room userspace implementation of the standard ACPI EC byte
//! protocol over ports 0x62/0x66. It deliberately contains no register policy:
//! the privileged backend whitelists which EC offsets may be read or written.
//! The state machine implements the architectural transaction facts (command
//! byte, bounded write bytes, bounded response bytes, 500 ms deadline) without
//! copying kernel driver code.

use std::fmt;
use std::time::{Duration, Instant};

pub const EC_DATA_PORT: u16 = 0x62;
pub const EC_STATUS_COMMAND_PORT: u16 = 0x66;
pub const EC_COMMAND_READ: u8 = 0x80;
pub const EC_COMMAND_WRITE: u8 = 0x81;
pub const EC_STATUS_OBF: u8 = 0x01;
pub const EC_STATUS_IBF: u8 = 0x02;
pub const EC_STATUS_SCI: u8 = 0x20;
pub const EC_TRANSACTION_TIMEOUT: Duration = Duration::from_millis(500);

pub type PortIoResult<T> = Result<T, String>;

pub trait EcPortIo {
    fn read_port(&mut self, port: u16) -> PortIoResult<u8>;
    fn write_port(&mut self, port: u16, value: u8) -> PortIoResult<()>;
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EcTransactionError {
    Timeout(&'static str),
    Io(String),
    Shape(&'static str),
}

impl fmt::Display for EcTransactionError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Timeout(stage) => write!(f, "ACPI EC transaction timed out while {stage}"),
            Self::Io(detail) => write!(f, "ACPI EC port I/O failed: {detail}"),
            Self::Shape(reason) => f.write_str(reason),
        }
    }
}

impl std::error::Error for EcTransactionError {}

fn port_read<P: EcPortIo>(ports: &mut P, port: u16) -> Result<u8, EcTransactionError> {
    ports.read_port(port).map_err(EcTransactionError::Io)
}

fn port_write<P: EcPortIo>(
    ports: &mut P,
    port: u16,
    value: u8,
) -> Result<(), EcTransactionError> {
    ports.write_port(port, value).map_err(EcTransactionError::Io)
}

fn ec_transaction_with_timeout<P: EcPortIo>(
    ports: &mut P,
    command: u8,
    write_data: &[u8],
    read_data: &mut [u8],
    timeout: Duration,
) -> Result<(), EcTransactionError> {
    if write_data.len() > 2 || read_data.len() > 1 {
        return Err(EcTransactionError::Shape(
            "ACPI EC transaction shape exceeds the bounded read/write forms used by power-mode",
        ));
    }
    let start = Instant::now();
    let mut command_sent = false;
    let mut write_index = 0_usize;
    let mut read_index = 0_usize;

    loop {
        if start.elapsed() >= timeout {
            let stage = if !command_sent {
                "waiting for quiescent status before command"
            } else if write_index < write_data.len() {
                "waiting for input-buffer-free while writing transaction data"
            } else if read_index < read_data.len() {
                "waiting for output-buffer-full response data"
            } else {
                "waiting for transaction completion"
            };
            return Err(EcTransactionError::Timeout(stage));
        }

        let status = port_read(ports, EC_STATUS_COMMAND_PORT)?;
        let input_free = status & EC_STATUS_IBF == 0;
        let output_full = status & EC_STATUS_OBF != 0;
        let sci_pending = status & EC_STATUS_SCI != 0;

        if !command_sent {
            // Never start a transaction while a foreign output byte or a
            // pending system-control interrupt is visible. Draining another
            // owner's byte would corrupt both transactions, and interrupting
            // a query the ACPI driver has not collected yet can desynchronize
            // the firmware event channel. The byte is left untouched: if the
            // condition does not clear inside the shared deadline, the whole
            // transaction fails closed instead.
            if input_free && !output_full && !sci_pending {
                port_write(ports, EC_STATUS_COMMAND_PORT, command)?;
                command_sent = true;
            }
        } else if write_index < write_data.len() {
            if input_free {
                port_write(ports, EC_DATA_PORT, write_data[write_index])?;
                write_index += 1;
            }
        } else if read_index < read_data.len() {
            if output_full {
                read_data[read_index] = port_read(ports, EC_DATA_PORT)?;
                read_index += 1;
            }
        } else if input_free {
            return Ok(());
        }

        // The EC normally answers in microseconds, but host drivers are
        // allowed hundreds of milliseconds. A short sleep avoids a CPU-burning
        // poll while preserving the strict overall deadline.
        std::thread::sleep(Duration::from_micros(250));
    }
}

/// Execute one bounded ACPI EC transaction. The caller is responsible for
/// holding the transaction-scope serialization guard; this function only
/// implements the byte-level state machine and never retries indefinitely.
pub fn ec_transaction<P: EcPortIo>(
    ports: &mut P,
    command: u8,
    write_data: &[u8],
    read_data: &mut [u8],
) -> Result<(), EcTransactionError> {
    ec_transaction_with_timeout(
        ports,
        command,
        write_data,
        read_data,
        EC_TRANSACTION_TIMEOUT,
    )
}

pub fn ec_read_byte<P: EcPortIo>(
    ports: &mut P,
    register: u8,
) -> Result<u8, EcTransactionError> {
    let mut out = [0_u8; 1];
    ec_transaction(ports, EC_COMMAND_READ, &[register], &mut out)?;
    Ok(out[0])
}

/// Internal primitive for the future bounded fan-write implementation. It is
/// deliberately not exposed through IPC and is never called by the read-only
/// qualification path.
#[allow(dead_code)]
pub(crate) fn ec_write_byte<P: EcPortIo>(
    ports: &mut P,
    register: u8,
    value: u8,
) -> Result<(), EcTransactionError> {
    ec_transaction(ports, EC_COMMAND_WRITE, &[register, value], &mut [])
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::VecDeque;

    #[derive(Default)]
    struct FakePorts {
        status_reads: usize,
        ibf_clear_after: usize,
        foreign_obf_until_read: usize,
        sci_until_read: usize,
        command: Option<u8>,
        data_writes: Vec<u8>,
        response: VecDeque<u8>,
        port_writes: Vec<(u16, u8)>,
    }

    impl FakePorts {
        fn responsive(command_response: u8) -> Self {
            Self {
                ibf_clear_after: 1,
                response: VecDeque::from([command_response]),
                ..Self::default()
            }
        }
    }

    impl EcPortIo for FakePorts {
        fn read_port(&mut self, port: u16) -> PortIoResult<u8> {
            match port {
                EC_STATUS_COMMAND_PORT => {
                    self.status_reads += 1;
                    let mut status = 0;
                    if self.status_reads <= self.ibf_clear_after {
                        status |= EC_STATUS_IBF;
                    }
                    if self.command.is_none() {
                        // Foreign/owned noise visible strictly before our
                        // command: a byte belonging to someone else's
                        // transaction, or a pending system-control interrupt.
                        if self.status_reads <= self.foreign_obf_until_read {
                            status |= EC_STATUS_OBF;
                        }
                        if self.status_reads <= self.sci_until_read {
                            status |= EC_STATUS_SCI;
                        }
                    }
                    if !self.response.is_empty() && self.command == Some(EC_COMMAND_READ) {
                        status |= EC_STATUS_OBF;
                    }
                    Ok(status)
                }
                EC_DATA_PORT => self
                    .response
                    .pop_front()
                    .ok_or_else(|| "no response".to_owned()),
                _ => Err("unexpected port".to_owned()),
            }
        }

        fn write_port(&mut self, port: u16, value: u8) -> PortIoResult<()> {
            self.port_writes.push((port, value));
            if port == EC_STATUS_COMMAND_PORT {
                self.command = Some(value);
                self.status_reads = 0;
            } else if port == EC_DATA_PORT {
                self.data_writes.push(value);
                self.status_reads = 0;
            } else {
                return Err("unexpected port".to_owned());
            }
            Ok(())
        }
    }

    #[test]
    fn read_transaction_uses_command_offset_then_reads_one_response() {
        let mut ports = FakePorts::responsive(0x5A);
        let value = ec_read_byte(&mut ports, 0x70).unwrap();
        assert_eq!(value, 0x5A);
        assert_eq!(
            ports.port_writes[0],
            (EC_STATUS_COMMAND_PORT, EC_COMMAND_READ)
        );
        assert_eq!(ports.port_writes[1], (EC_DATA_PORT, 0x70));
        assert_eq!(ports.data_writes, vec![0x70]);
    }

    #[test]
    fn write_transaction_uses_command_offset_value_and_no_response() {
        let mut ports = FakePorts::responsive(0);
        ec_write_byte(&mut ports, 0x4B, 32).unwrap();
        assert_eq!(
            ports.port_writes[0],
            (EC_STATUS_COMMAND_PORT, EC_COMMAND_WRITE)
        );
        assert_eq!(ports.port_writes[1], (EC_DATA_PORT, 0x4B));
        assert_eq!(ports.port_writes[2], (EC_DATA_PORT, 32));
    }

    #[test]
    fn transaction_is_fail_closed_when_input_buffer_never_frees() {
        let mut ports = FakePorts {
            ibf_clear_after: usize::MAX,
            ..FakePorts::responsive(0)
        };
        let mut out = [0_u8];
        let result = ec_transaction_with_timeout(
            &mut ports,
            EC_COMMAND_READ,
            &[0x70],
            &mut out,
            Duration::from_millis(2),
        );
        assert_eq!(
            result,
            Err(EcTransactionError::Timeout(
                "waiting for quiescent status before command"
            ))
        );
    }

    #[test]
    fn foreign_output_byte_is_never_drained_and_blocks_fail_closed() {
        let mut ports = FakePorts {
            foreign_obf_until_read: usize::MAX,
            ..FakePorts::responsive(0x5A)
        };
        let mut out = [0_u8];
        let result = ec_transaction_with_timeout(
            &mut ports,
            EC_COMMAND_READ,
            &[0x70],
            &mut out,
            Duration::from_millis(2),
        );
        assert_eq!(
            result,
            Err(EcTransactionError::Timeout(
                "waiting for quiescent status before command"
            ))
        );
        // The command was never written and no data-port read stole the
        // foreign byte.
        assert!(ports.port_writes.is_empty());
    }

    #[test]
    fn pending_sci_blocks_command_fail_closed() {
        let mut ports = FakePorts {
            sci_until_read: usize::MAX,
            ..FakePorts::responsive(0x5A)
        };
        let mut out = [0_u8];
        let result = ec_transaction_with_timeout(
            &mut ports,
            EC_COMMAND_READ,
            &[0x70],
            &mut out,
            Duration::from_millis(2),
        );
        assert_eq!(
            result,
            Err(EcTransactionError::Timeout(
                "waiting for quiescent status before command"
            ))
        );
        assert!(ports.port_writes.is_empty());
    }

    #[test]
    fn transient_foreign_noise_clears_and_transaction_proceeds() {
        let mut ports = FakePorts {
            foreign_obf_until_read: 2,
            sci_until_read: 3,
            ..FakePorts::responsive(0x5A)
        };
        let value = ec_read_byte(&mut ports, 0x70).unwrap();
        assert_eq!(value, 0x5A);
        assert_eq!(
            ports.port_writes[0],
            (EC_STATUS_COMMAND_PORT, EC_COMMAND_READ)
        );
    }
}
