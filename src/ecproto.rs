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
/// Coarse status-poll cadence for the tail of an unhealthy transaction. The
/// young-transaction window is spin-polled (see `EC_SPIN_PHASE`); once a
/// transaction has outlived every healthy response time observed on this
/// machine, further tight polling only burns CPU against a byte that the
/// theft race has almost certainly already taken, so the tail relaxes to a
/// sleep-based cadence instead.
pub const EC_POLL_INTERVAL: Duration = Duration::from_micros(500);
/// Young-transaction spin window. Live measurement on this machine: healthy
/// EC responses arrive in 0.4-4 ms, response bytes are stolen by concurrent
/// EC consumers within roughly a millisecond of production, and
/// thread::sleep cannot poll below a ~650 us median granularity — so the
/// only polling cadence that reliably beats the theft race is a spin on the
/// port read itself. 8 ms covers the slowest healthy response twice over
/// while bounding worst-case spin cost per attempt.
pub const EC_SPIN_PHASE: Duration = Duration::from_millis(8);
/// Bounded whole-transaction retry count. The Linux driver restarts a failed
/// transaction up to five times because interleaving kernel/firmware traffic
/// and firmware-internal delays make single attempts genuinely lossy; a fresh
/// command write is the de-facto transaction reset. minibook-toolkit is more
/// conservative: three attempts, never unbounded.
pub const EC_MAX_ATTEMPTS: u32 = 3;
/// Quiet pause between whole-transaction attempts so the firmware can finish
/// or internally time out whatever state the aborted attempt left behind.
/// The live E2 measurement established the failure mechanism as theft/race
/// (a timed-out transaction NEVER produces a late output byte, and passive
/// noise is zero on this machine) with successful responses arriving in
/// 0.4-4 ms; a 5 ms pause is far inside the window in which the aborted
/// transaction's firmware state collides with the retry command, turning
/// one stolen byte into a self-sustaining desynchronization cascade. 75 ms
/// gives the firmware two orders of magnitude of settling headroom over the
/// observed healthy-response maximum while keeping the worst-case bounded
/// operation cost inside the qualification-time budget.
pub const EC_RETRY_PAUSE: Duration = Duration::from_millis(75);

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
            "ACPI EC transaction shape exceeds the bounded read/write forms used by minibook-toolkit",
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

        // Poll pacing is evidence-driven on this machine, and the evidence
        // inverted the initial design assumption. Live matrix measurements:
        // inline single-attempt reads polling at an effective ~660 us cadence
        // succeed 18/18 back-to-back, while this state machine polling at an
        // effective ~1079 us cadence failed ~90% of transactions — and timed-
        // out transactions never produce a late output byte even 1000 ms
        // later. Successful responses always arrive within 0.4-4 ms. The
        // mechanism is a response-byte theft race: some concurrent EC consumer
        // (the Windows ACPI stack's own traffic) collects output bytes within
        // roughly a millisecond of production, so the survival probability of
        // a response byte collapses as the poll window approaches the thief's
        // own cadence. Sleep-based polling cannot go tighter: measured on this
        // machine, thread::sleep(250us) actually wakes at a ~660 us median.
        // The only sub-theft-window cadence available is a spin on the port
        // read itself (~15-30 us per iteration through the ioctl). Therefore:
        // spin while the transaction is young — every healthy response arrives
        // inside 4 ms, so 8 ms covers it twice over — then back off to coarse
        // sleeps for the remainder of the deadline to bound worst-case CPU.
        // Write pacing is not weakened by this: data bytes are still gated on
        // the hardware-visible IBF state, exactly as before.
        if start.elapsed() < EC_SPIN_PHASE {
            std::hint::spin_loop();
        } else {
            std::thread::sleep(EC_POLL_INTERVAL);
        }
    }
}

/// Execute one bounded ACPI EC transaction with the kernel-proven tolerance
/// pattern: a timed-out transaction is restarted from scratch up to
/// `EC_MAX_ATTEMPTS` times. Retries apply only to timeouts, never to port
/// I/O errors or shape violations. The restart writes the command byte anew,
/// which is the de-facto transaction reset used by the Linux driver; no
/// output byte is ever drained, so a stuck foreign/late OBF still fails the
/// operation closed rather than corrupting ownership.
pub fn ec_transaction_resilient<P: EcPortIo>(
    ports: &mut P,
    command: u8,
    write_data: &[u8],
    read_data: &mut [u8],
) -> Result<(), EcTransactionError> {
    let mut last_timeout: Option<EcTransactionError> = None;
    for attempt in 1..=EC_MAX_ATTEMPTS {
        match ec_transaction(ports, command, write_data, read_data) {
            Ok(()) => return Ok(()),
            Err(error @ EcTransactionError::Timeout(_)) => {
                last_timeout = Some(error);
                if attempt < EC_MAX_ATTEMPTS {
                    std::thread::sleep(EC_RETRY_PAUSE);
                }
            }
            Err(error) => return Err(error),
        }
    }
    Err(last_timeout.expect("at least one attempt always runs"))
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
    ec_transaction_resilient(ports, EC_COMMAND_READ, &[register], &mut out)?;
    Ok(out[0])
}

/// Bounded write primitive shared by the production fan controller and the
/// elevated qualification harness. It is deliberately not exposed through
/// IPC: the only callers are in-repo, and every one of them implements its
/// own register/value whitelist on top.
pub fn ec_write_byte<P: EcPortIo>(
    ports: &mut P,
    register: u8,
    value: u8,
) -> Result<(), EcTransactionError> {
    ec_transaction_resilient(ports, EC_COMMAND_WRITE, &[register, value], &mut [])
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
    fn resilient_retry_survives_wedged_attempts_but_single_attempt_does_not() {
        // Wedging fake: bytes are accepted exactly like the responsive fake,
        // but the first `wedges_left` command writes never produce a response
        // byte, modeling the firmware wedge observed on live hardware. The
        // retry's fresh command write is the de-facto reset that revives the
        // transaction.
        struct WedgingPorts {
            inner: FakePorts,
            wedges_left: usize,
            command_writes: usize,
        }

        impl EcPortIo for WedgingPorts {
            fn read_port(&mut self, port: u16) -> PortIoResult<u8> {
                self.inner.read_port(port)
            }

            fn write_port(&mut self, port: u16, value: u8) -> PortIoResult<()> {
                if port == EC_STATUS_COMMAND_PORT && value == EC_COMMAND_READ {
                    self.command_writes += 1;
                    if self.wedges_left > 0 {
                        self.wedges_left -= 1;
                        self.inner.response.clear();
                    } else if self.inner.response.is_empty() {
                        self.inner.response.push_back(0x5A);
                    }
                }
                self.inner.write_port(port, value)
            }
        }

        // Negative control: one single-attempt transaction cannot survive a
        // wedge; it times out fail-closed.
        let mut ports = WedgingPorts {
            inner: FakePorts::responsive(0),
            wedges_left: 1,
            command_writes: 0,
        };
        let mut out = [0_u8];
        let one = ec_transaction_with_timeout(
            &mut ports,
            EC_COMMAND_READ,
            &[0x70],
            &mut out,
            Duration::from_millis(2),
        );
        assert!(matches!(one, Err(EcTransactionError::Timeout(_))));

        // Production path: the resilient wrapper retries with fresh command
        // writes and therefore survives exactly two wedges on the third
        // attempt. This costs real time because each wedged attempt runs to
        // the full transaction deadline; that cost is the honest price of the
        // kernel-proven tolerance pattern.
        let mut ports = WedgingPorts {
            inner: FakePorts::responsive(0),
            wedges_left: 2,
            command_writes: 0,
        };
        let value = ec_read_byte(&mut ports, 0x70).unwrap();
        assert_eq!(value, 0x5A);
        assert_eq!(ports.command_writes, 3);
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
