//! The Nuvoton NCT6687D-R fan and board-sensor driver, written over a byte-level port
//! interface so the same code runs against PawnIO (`pawnio.rs`) and against the register
//! simulation (`fakes.rs`).
//!
//! Register sources (re-implemented from these public documents, not copied):
//! - `nct6687d` out-of-tree Linux driver, `nct6687.c` by Fred78290 (GPL): Super I/O
//!   chip ID at config registers 0x20/0x21 (ID 0xD590, mask 0xFFF0), logical device 0x0B
//!   (hardware monitor), its base address at 0x60/0x61 (`IOREGION_OFFSET 4` gives the EC
//!   access ports), the RPM, PWM, fan-mode (0xA00, bit set = manual) and command (0xA01,
//!   0x80 request / 0x40 done) registers, and temperatures at 0x100 + 2n with the half-degree
//!   bit in bit 7 of the next byte.
//! - LibreHardwareMonitor `Nct677X.cs` (MPL-2.0): EC access for NCT6687 uses a page,
//!   an index and a data port, and the NCT6687 fan-mode register is 0xA00.
//! - PawnIO.Modules `LpcIO.p` (GPL-2): the port-access primitives the PawnIO port adapter uses.
//!
//! Where the public sources disagree or do not reach, the item is marked in the code
//! as UNCONFIRMED. The msi_alt1 table is the one this board needs, and it is UNCONFIRMED
//! until it is checked against LibreHardwareMonitor on the board.

use crate::isa_lock::{busy, IsaGuard, IsaLock, NoLock, ACCESS_WAIT, HANDBACK_WAIT};
use std::io;

/// Byte-level access to the chip: Super I/O config ports and the EC/hardware-monitor
/// ports. [`crate::pawnio::PawnIoPortIo`] implements it on the real hardware through the
/// PawnIO LpcIO module; [`crate::fakes::FakeChip`] implements it as a register simulation.
pub trait PortIo: Send {
    fn read_port(&mut self, port: u16) -> io::Result<u8>;
    fn write_port(&mut self, port: u16, value: u8) -> io::Result<()>;
    /// Called once the Super I/O config sequence is entered. PawnIO uses it to find the
    /// logical device BARs, so the hardware monitor ports become permitted.
    fn config_mode_entered(&mut self) -> io::Result<()> {
        Ok(())
    }
}

/// A boxed port is a port, so the NCT detect path can be driven by an injected opener (#580 C8).
impl<P: PortIo + ?Sized> PortIo for Box<P> {
    fn read_port(&mut self, port: u16) -> io::Result<u8> {
        (**self).read_port(port)
    }
    fn write_port(&mut self, port: u16, value: u8) -> io::Result<()> {
        (**self).write_port(port, value)
    }
    fn config_mode_entered(&mut self) -> io::Result<()> {
        (**self).config_mode_entered()
    }
}

/// One fan header on the chip.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Channel {
    /// Header id used in profiles and the API, e.g. `cpu_fan`.
    pub id: &'static str,
    pub label: &'static str,
    /// 16-bit big-endian RPM register (high byte first). UNCONFIRMED byte order for NCT6687.
    pub rpm_reg: u16,
    pub pwm_read_reg: Option<u16>,
    pub pwm_write_reg: Option<u16>,
    /// The fan-mode register this header's bit lives in: [`MODE_REG`] or [`SYS_MODE_REG`].
    pub mode_reg: u16,
    /// Bit in `mode_reg`; set = manual, clear = BIOS/auto.
    pub mode_bit: Option<u8>,
}

impl Channel {
    /// A header this service can drive. Tach-only headers report RPM and nothing else.
    pub const fn controllable(&self) -> bool {
        self.pwm_write_reg.is_some() && self.pwm_read_reg.is_some() && self.mode_bit.is_some()
    }
}

/// A named, swappable channel table.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RegisterMap {
    pub name: &'static str,
    /// Bumped whenever a header-to-register mapping changes, so saved fan test results re-run.
    pub version: u32,
    /// `false` while the table is not checked against LibreHardwareMonitor on the board.
    pub confirmed: bool,
    pub channels: &'static [Channel],
}

/// Fan-mode register: one bit per fan index, set = manual (nct6687d `NCT6687_REG_FAN_CTRL_MODE`).
pub const MODE_REG: u16 = 0xA00;
/// Fan-mode register of the system-fan headers on MSI AM5 boards (LibreHardwareMonitor
/// `Nct677X` NCT6687DR branch, `FAN_CONTROL_MODE_REG` 0x80F). On the test B850, msi_alt1's
/// write registers (0xC70..0xBF8, bits in 0xA00) were accepted and never moved sys_fan3; the
/// DR branch drives SYSFAN1..6 at 0x265..0x260 with bits 7..2 of 0x80F (lighting session 2).
pub const SYS_MODE_REG: u16 = 0x80F;
/// Fan command register (nct6687d `NCT6687_REG_FAN_PWM_COMMAND`).
pub const COMMAND_REG: u16 = 0xA01;
pub const CMD_REQUEST: u8 = 0x80;
pub const CMD_DONE: u8 = 0x40;
/// Fan engine status (nct6687d `NCT6687_REG_FAN_ENGINE_STS`). The EC acknowledges the
/// command register here, never in 0xA01 itself.
pub const ENGINE_STS_REG: u16 = 0xCF8;
/// nct6687d `NCT6687_FAN_CFG_PHASE`: the EC is in the configuration phase.
pub const STS_PHASE: u8 = 1 << 3;
/// nct6687d `NCT6687_FAN_CFG_INVALID`: the EC rejected the new configuration.
pub const STS_INVALID: u8 = 1 << 4;
/// nct6687d `NCT6687_FAN_CFG_CHECK_DONE`: the EC checked the new configuration.
pub const STS_CHECK_DONE: u8 = 1 << 5;
/// nct6687d `NCT6687_FAN_CFG_LOCK`: the fan register set is locked.
pub const STS_LOCK: u8 = 1 << 6;
/// Polls of the engine status per wait, 1 ms apart: nct6687d waits up to a second.
const CFG_POLLS: u32 = 1000;
/// Board temperature registers: `0x100 + 2n` (integer), `+1` bit 7 = half degree.
pub const TEMP_BASE_REG: u16 = 0x100;

/// LibreHardwareMonitor shows four board temperatures on this chip and they matched the
/// readings exactly: CPU Core, System, VRM MOS and Chipset are `board_temp0..3`. The
/// registers behind `board_temp4..6` are on the chip but no sensor is attached to them: they
/// read 0.0 °C, which the editor would draw as a real temperature. The list stops at
/// `board_temp3`. The ids `board_temp0..3` are kept as they are: a fan profile may name one.
pub const BOARD_SENSORS: [&str; 4] = [
    "board_temp0",
    "board_temp1",
    "board_temp2",
    "board_temp3",
];

/// Default mapping (nct6687d `reg_rpm`/`reg_pwm`/`reg_pwm_write` defaults). Fan 1 is the CPU
/// fan and fan 2 the pump by that driver's convention.
pub const DEFAULT_MAP: RegisterMap = RegisterMap {
    name: "default",
    version: 1,
    confirmed: true,
    channels: &[
        Channel { id: "cpu_fan", label: "CPU fan", rpm_reg: 0x140, pwm_read_reg: Some(0x160), pwm_write_reg: Some(0xA28), mode_reg: MODE_REG, mode_bit: Some(0) },
        Channel { id: "pump_fan", label: "Pump fan", rpm_reg: 0x142, pwm_read_reg: Some(0x161), pwm_write_reg: Some(0xA29), mode_reg: MODE_REG, mode_bit: Some(1) },
        Channel { id: "sys_fan1", label: "System fan 1", rpm_reg: 0x144, pwm_read_reg: Some(0x162), pwm_write_reg: Some(0xA2A), mode_reg: MODE_REG, mode_bit: Some(2) },
        Channel { id: "sys_fan2", label: "System fan 2", rpm_reg: 0x146, pwm_read_reg: Some(0x163), pwm_write_reg: Some(0xA2B), mode_reg: MODE_REG, mode_bit: Some(3) },
        Channel { id: "sys_fan3", label: "System fan 3", rpm_reg: 0x148, pwm_read_reg: Some(0x164), pwm_write_reg: Some(0xA2C), mode_reg: MODE_REG, mode_bit: Some(4) },
        Channel { id: "sys_fan4", label: "System fan 4", rpm_reg: 0x14A, pwm_read_reg: Some(0x165), pwm_write_reg: Some(0xA2D), mode_reg: MODE_REG, mode_bit: Some(5) },
        Channel { id: "sys_fan5", label: "System fan 5", rpm_reg: 0x14C, pwm_read_reg: Some(0x166), pwm_write_reg: Some(0xA2E), mode_reg: MODE_REG, mode_bit: Some(6) },
        Channel { id: "sys_fan6", label: "System fan 6", rpm_reg: 0x14E, pwm_read_reg: Some(0x167), pwm_write_reg: Some(0xA2F), mode_reg: MODE_REG, mode_bit: Some(7) },
    ],
};

/// The `msi_alt1` mapping that nct6687d applies to MSI boards in the B850 family. UNCONFIRMED:
/// the register addresses are taken from that driver's table and must be checked against
/// LibreHardwareMonitor's readings on this board before any write (spec, fans line 9).
/// The ninth tach-only fan (`pump_fan2`) has RPM only.
pub const MSI_ALT1_MAP: RegisterMap = RegisterMap {
    name: "msi_alt1",
    version: 1,
    confirmed: false,
    channels: &[
        Channel { id: "cpu_fan", label: "CPU fan", rpm_reg: 0x140, pwm_read_reg: Some(0x160), pwm_write_reg: Some(0xA28), mode_reg: MODE_REG, mode_bit: Some(0) },
        Channel { id: "pump_fan", label: "Pump fan", rpm_reg: 0x142, pwm_read_reg: Some(0x161), pwm_write_reg: Some(0xA29), mode_reg: MODE_REG, mode_bit: Some(1) },
        Channel { id: "sys_fan1", label: "System fan 1", rpm_reg: 0x15E, pwm_read_reg: Some(0xE05), pwm_write_reg: Some(0x265), mode_reg: SYS_MODE_REG, mode_bit: Some(7) },
        Channel { id: "sys_fan2", label: "System fan 2", rpm_reg: 0x15C, pwm_read_reg: Some(0xE04), pwm_write_reg: Some(0x264), mode_reg: SYS_MODE_REG, mode_bit: Some(6) },
        Channel { id: "sys_fan3", label: "System fan 3", rpm_reg: 0x15A, pwm_read_reg: Some(0xE03), pwm_write_reg: Some(0x263), mode_reg: SYS_MODE_REG, mode_bit: Some(5) },
        Channel { id: "sys_fan4", label: "System fan 4", rpm_reg: 0x158, pwm_read_reg: Some(0xE02), pwm_write_reg: Some(0x262), mode_reg: SYS_MODE_REG, mode_bit: Some(4) },
        Channel { id: "sys_fan5", label: "System fan 5", rpm_reg: 0x156, pwm_read_reg: Some(0xE01), pwm_write_reg: Some(0x261), mode_reg: SYS_MODE_REG, mode_bit: Some(3) },
        Channel { id: "sys_fan6", label: "System fan 6", rpm_reg: 0x154, pwm_read_reg: Some(0xE00), pwm_write_reg: Some(0x260), mode_reg: SYS_MODE_REG, mode_bit: Some(2) },
        Channel { id: "pump_fan2", label: "Pump fan 2 (tach only)", rpm_reg: 0x144, pwm_read_reg: None, pwm_write_reg: None, mode_reg: MODE_REG, mode_bit: None },
    ],
};

/// Every channel table the service has. The fan-rule vectors (#507) read the headers from here, so
/// a new board's table must be listed: `every_register_map_is_in_maps` fails until it is.
pub const MAPS: &[RegisterMap] = &[DEFAULT_MAP, MSI_ALT1_MAP];

/// Super I/O config port, slot 0 of PawnIO's LpcIO module.
pub const SIO_PORT: u16 = 0x2E;
/// The second Super I/O config port, LpcIO slot 1. The test B850 has nothing at 0x2E (LpcIO's
/// `find_bars` read chip id 0x00/0xFF there, lighting session 2), so both are probed, in this
/// order, as LibreHardwareMonitor does.
pub const SIO_PORT_ALT: u16 = 0x4E;
/// The Super I/O ports by LpcIO slot index.
pub const SIO_PORTS: [u16; 2] = [SIO_PORT, SIO_PORT_ALT];
/// Hardware-monitor base the chip must report for this board.
pub const EXPECTED_HWM_BASE: u16 = 0xA20;
const SIO_CHIP_ID_HI: u8 = 0x20;
const SIO_CHIP_ID_LO: u8 = 0x21;
const SIO_LD_SELECT: u8 = 0x07;
const SIO_LD_HWM: u8 = 0x0B;
const SIO_ADDR_HI: u8 = 0x60;
const SIO_ADDR_LO: u8 = 0x61;
const SIO_ENTER_KEY: u8 = 0x87;
const SIO_EXIT_KEY: u8 = 0xAA;
/// Written to the EC page register before the page itself.
const EC_PAGE_SELECT: u8 = 0xFF;
pub const NCT6687_CHIP_ID: u16 = 0xD590;
pub const CHIP_ID_MASK: u16 = 0xFFF0;

#[derive(Debug, thiserror::Error)]
pub enum ChipError {
    #[error("port io: {0}")]
    Io(#[from] io::Error),
    #[error("no NCT6687D-R at Super I/O port {port:#x} (chip id {id:#06x})")]
    NotFound { port: u16, id: u16 },
    #[error("hardware monitor at {found:#X}, expected {expected:#X}")]
    WrongBase { found: u16, expected: u16 },
    #[error("command {0:#04x} was never acknowledged")]
    CommandTimeout(u16),
    #[error("register {reg:#06x} read back {read:#04x}, wrote {wrote:#04x}")]
    Readback { reg: u16, wrote: u8, read: u8 },
}

/// What the service needs from a fan chip, by header index.
pub trait FanChip: Send {
    fn chip_name(&self) -> String;
    /// The channel map in use (`RegisterMap::name`). Checked against `chip.toml`.
    fn map_name(&self) -> &'static str;
    fn channels(&self) -> &'static [Channel];
    fn board_sensor_names(&self) -> &'static [&'static str];
    /// Keeps other programs off the chip until the guard is dropped, for steps on `channel` that
    /// must not be parted. `None` where the header has no turns to take.
    fn take_turn(&mut self, _channel: usize) -> io::Result<Option<Box<dyn IsaGuard>>> {
        Ok(None)
    }
    /// Current RPM, `None` when the chip reports nothing usable.
    fn read_rpm(&mut self, channel: usize) -> io::Result<Option<u32>>;
    /// Duty the chip reports, 0..=100, `None` for tach-only headers.
    fn read_duty_percent(&mut self, channel: usize) -> io::Result<Option<u8>>;
    /// The chip's manual-mode bit for this header.
    fn read_manual(&mut self, channel: usize) -> io::Result<bool>;
    /// Sets or clears manual mode, then reads the bit back and checks it.
    fn set_manual(&mut self, channel: usize, manual: bool) -> io::Result<()>;
    /// Writes a duty and waits for the chip to acknowledge it. Fails for tach-only headers.
    fn write_duty_percent(&mut self, channel: usize, percent: u8) -> io::Result<()>;
    /// Lowest manual duty percent this channel accepts on the hardware (#923).
    fn min_duty_percent(&self, _channel: usize) -> u8 {
        0
    }
    /// Board sensor in degrees C, `None` for an unknown name.
    fn read_board_temp(&mut self, name: &str) -> io::Result<Option<f32>>;
    /// The fan-mode registers, whole, as `(register, value)`.
    /// No default: a wrapper that forgot to forward it would silently drop the fan test's checks.
    fn mode_registers(&mut self) -> io::Result<Vec<(u16, u8)>>;
    /// Whether nobody has the chip's configuration window open or asked for.
    fn config_idle(&mut self) -> io::Result<bool>;
}

fn bad_channel(channel: usize) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidInput, format!("no header index {channel}"))
}

fn sio_write<P: PortIo>(io: &mut P, sio: u16, reg: u8, value: u8) -> io::Result<()> {
    io.write_port(sio, reg)?;
    io.write_port(sio + 1, value)
}

fn sio_read<P: PortIo>(io: &mut P, sio: u16, reg: u8) -> io::Result<u8> {
    io.write_port(sio, reg)?;
    io.read_port(sio + 1)
}

/// The NCT6687D-R driver over a [`PortIo`].
pub struct Nct6687<P: PortIo> {
    io: P,
    base: u16,
    map: RegisterMap,
    /// The turns monitoring programs take at these ports (#924).
    lock: Box<dyn IsaLock>,
    /// The last handback did not get its turn: the next ones do not wait the long time again.
    holder_stuck: bool,
}

impl<P: PortIo> Nct6687<P> {
    /// Identifies the chip through Super I/O, checks its hardware-monitor base is
    /// [`EXPECTED_HWM_BASE`], and leaves the chip in run mode. Never writes a fan register.
    pub fn detect(io: P, map: RegisterMap) -> Result<Self, ChipError> {
        Self::detect_at(io, map, SIO_PORT)
    }

    /// [`detect`](Self::detect) at the Super I/O config port `sio` (0x2E or 0x4E).
    pub fn detect_at(io: P, map: RegisterMap, sio: u16) -> Result<Self, ChipError> {
        Self::detect_at_with(io, map, sio, Box::new(NoLock))
    }

    /// [`detect_at`](Self::detect_at), taking turns through `lock` from here on. The chip is
    /// needed for a handback, so detect goes on after [`HANDBACK_WAIT`] without its turn.
    pub fn detect_at_with(mut io: P, map: RegisterMap, sio: u16, lock: Box<dyn IsaLock>) -> Result<Self, ChipError> {
        let turn = lock.lock(HANDBACK_WAIT);
        if turn.is_none() {
            tracing::warn!("another program kept the fan chip; looking for the chip anyway");
        }
        io.write_port(sio, SIO_ENTER_KEY)?;
        io.write_port(sio, SIO_ENTER_KEY)?;
        let probed = io
            .config_mode_entered()
            .map_err(ChipError::from)
            .and_then(|()| probe(&mut io, sio));
        // Always leave config mode, even when entering it or the probe failed.
        let exit = io.write_port(sio, SIO_EXIT_KEY);
        drop(turn);
        let base = probed?;
        exit?;
        Ok(Self { io, base, map, lock, holder_stuck: false })
    }

    /// The hardware-monitor base the chip reported.
    pub fn base(&self) -> u16 {
        self.base
    }

    /// Latches the page and index of `reg` in EC port 1 (base + 4). The page register takes
    /// `EC_PAGE_SELECT` first, then the page (nct6687d `nct6687_read`/`nct6687_write`, and
    /// LibreHardwareMonitor). Without the select the chip never latches the page and every
    /// read returns the same stale byte (lighting session 2: 1028 RPM and 4 C everywhere).
    fn ec_select(&mut self, reg: u16) -> io::Result<()> {
        self.io.write_port(self.base + 4, EC_PAGE_SELECT)?;
        self.io.write_port(self.base + 4, (reg >> 8) as u8)?;
        self.io.write_port(self.base + 5, (reg & 0xFF) as u8)
    }

    fn ec_read(&mut self, reg: u16) -> io::Result<u8> {
        self.ec_select(reg)?;
        self.io.read_port(self.base + 6)
    }

    /// One EC register read: the page and index select, then the data read. The same primitive
    /// every read in this driver uses, exposed for read-only tools such as the
    /// `bios_curve_probe` example. It never writes anything but the page and index latch.
    pub fn read_register(&mut self, reg: u16) -> io::Result<u8> {
        let _turn = self.turn()?;
        self.ec_read(reg)
    }

    /// The turn for a read or a duty write. Without it no port is touched.
    fn turn(&mut self) -> io::Result<Box<dyn IsaGuard>> {
        let turn = self.lock.lock(ACCESS_WAIT).ok_or_else(busy)?;
        self.holder_stuck = false;
        Ok(turn)
    }

    /// The turn for a handback to BIOS, which never depends on another program: after
    /// [`HANDBACK_WAIT`] it writes without one. While the holder keeps it, later handbacks wait
    /// only [`ACCESS_WAIT`], so handing back every header does not take 2 s each.
    fn handback_turn(&mut self) -> Option<Box<dyn IsaGuard>> {
        let wait = if self.holder_stuck { ACCESS_WAIT } else { HANDBACK_WAIT };
        let turn = self.lock.lock(wait);
        if turn.is_none() && !self.holder_stuck {
            tracing::warn!("another program kept the fan chip; handing the fan back to BIOS anyway");
        }
        self.holder_stuck = turn.is_none();
        turn
    }

    fn ec_write(&mut self, reg: u16, value: u8) -> io::Result<()> {
        self.ec_select(reg)?;
        self.io.write_port(self.base + 6, value)
    }

    /// Polls the engine status until `done` holds, 1 ms apart, at most [`CFG_POLLS`] times.
    fn wait_sts(&mut self, done: impl Fn(&mut Self, u8) -> io::Result<bool>) -> io::Result<Option<u8>> {
        for _ in 0..CFG_POLLS {
            let sts = self.ec_read(ENGINE_STS_REG)?;
            if done(self, sts)? {
                return Ok(Some(sts));
            }
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
        Ok(None)
    }

    /// nct6687d `start_fan_cfg_update`.
    fn cfg_start(&mut self) -> io::Result<()> {
        let sts = self.ec_read(ENGINE_STS_REG)?;
        if sts & STS_LOCK == 0 && sts & STS_PHASE != 0 {
            return Ok(()); // already accessible
        }
        // Wait for any earlier configuration phase to end and the request bit to clear.
        let idle = self.wait_sts(|chip, sts| {
            Ok(sts & STS_PHASE == 0 && chip.ec_read(COMMAND_REG)? & CMD_REQUEST == 0)
        })?;
        if idle.is_none() {
            return Err(io::Error::other("the EC is stuck in its configuration phase"));
        }
        self.ec_write(COMMAND_REG, CMD_REQUEST)?;
        let open = self.wait_sts(|_, sts| Ok(sts & STS_LOCK == 0 && sts & STS_PHASE != 0))?;
        if open.is_none() {
            return Err(io::Error::other(ChipError::CommandTimeout(COMMAND_REG).to_string()));
        }
        Ok(())
    }

    /// Inside the window: the manual bit, then the duty, read back.
    fn write_inside_cfg(&mut self, mode_reg: u16, reg: u16, bit: u8, raw: u8) -> io::Result<()> {
        let mode = self.ec_read(mode_reg)?;
        self.ec_write(mode_reg, mode | (1 << bit))?;
        self.ec_write(reg, raw)?;
        let read = self.ec_read(reg)?;
        if read != raw {
            return Err(io::Error::other(ChipError::Readback { reg, wrote: raw, read }.to_string()));
        }
        Ok(())
    }

    /// nct6687d `finish_fan_cfg_update`.
    fn cfg_finish(&mut self) -> io::Result<()> {
        let sts = self.ec_read(ENGINE_STS_REG)?;
        if sts & STS_LOCK != 0 || sts & STS_PHASE == 0 {
            return Err(io::Error::other("the fan registers were not open when closing them"));
        }
        self.ec_write(COMMAND_REG, CMD_DONE)?;
        let Some(sts) = self.wait_sts(|_, sts| Ok(sts & STS_CHECK_DONE != 0))? else {
            return Err(io::Error::other("the EC never accepted the new fan configuration"));
        };
        if sts & STS_INVALID != 0 {
            return Err(io::Error::other("the EC rejected the new fan configuration as invalid"));
        }
        if sts & STS_LOCK == 0 {
            return Err(io::Error::other("the fan registers are still open after the update"));
        }
        Ok(())
    }

    fn channel(&self, channel: usize) -> io::Result<Channel> {
        self.map.channels.get(channel).copied().ok_or_else(|| bad_channel(channel))
    }
}

fn probe<P: PortIo>(io: &mut P, sio: u16) -> Result<u16, ChipError> {
    let id = (u16::from(sio_read(io, sio, SIO_CHIP_ID_HI)?) << 8)
        | u16::from(sio_read(io, sio, SIO_CHIP_ID_LO)?);
    if id & CHIP_ID_MASK != NCT6687_CHIP_ID {
        return Err(ChipError::NotFound { port: sio, id });
    }
    sio_write(io, sio, SIO_LD_SELECT, SIO_LD_HWM)?;
    let base = (u16::from(sio_read(io, sio, SIO_ADDR_HI)?) << 8)
        | u16::from(sio_read(io, sio, SIO_ADDR_LO)?);
    if base != EXPECTED_HWM_BASE {
        return Err(ChipError::WrongBase { found: base, expected: EXPECTED_HWM_BASE });
    }
    Ok(base)
}

impl<P: PortIo> FanChip for Nct6687<P> {
    fn chip_name(&self) -> String {
        format!("NCT6687D-R @ {:#X}", self.base)
    }

    fn map_name(&self) -> &'static str {
        self.map.name
    }

    fn channels(&self) -> &'static [Channel] {
        self.map.channels
    }

    fn board_sensor_names(&self) -> &'static [&'static str] {
        &BOARD_SENSORS
    }

    fn take_turn(&mut self, _channel: usize) -> io::Result<Option<Box<dyn IsaGuard>>> {
        self.turn().map(Some)
    }

    fn read_rpm(&mut self, channel: usize) -> io::Result<Option<u32>> {
        let c = self.channel(channel)?;
        let _turn = self.turn()?;
        let hi = self.ec_read(c.rpm_reg)?;
        let lo = self.ec_read(c.rpm_reg + 1)?;
        Ok(Some(u32::from(hi) << 8 | u32::from(lo)))
    }

    fn read_duty_percent(&mut self, channel: usize) -> io::Result<Option<u8>> {
        let c = self.channel(channel)?;
        let Some(reg) = c.pwm_read_reg else { return Ok(None) };
        let _turn = self.turn()?;
        let raw = self.ec_read(reg)?;
        // 0..=255 raw duty to 0..=100 percent, rounded.
        Ok(Some(((u32::from(raw) * 100 + 127) / 255) as u8))
    }

    fn read_manual(&mut self, channel: usize) -> io::Result<bool> {
        let c = self.channel(channel)?;
        let Some(bit) = c.mode_bit else { return Ok(false) };
        let _turn = self.turn()?;
        Ok(self.ec_read(c.mode_reg)? & (1 << bit) != 0)
    }

    /// The mode bit changes inside the configuration window, as LibreHardwareMonitor's DR
    /// path does. A handback must never depend on the handshake, so when the window cannot be
    /// opened the bit is still written, directly.
    fn set_manual(&mut self, channel: usize, manual: bool) -> io::Result<()> {
        let c = self.channel(channel)?;
        let bit = c.mode_bit.ok_or_else(|| bad_channel(channel))?;
        let _turn = if manual { Some(self.turn()?) } else { self.handback_turn() };
        let window = self.cfg_start().is_ok();
        let current = self.ec_read(c.mode_reg)?;
        let wanted = if manual { current | (1 << bit) } else { current & !(1 << bit) };
        let written = self.ec_write(c.mode_reg, wanted);
        if window {
            if let Err(e) = self.cfg_finish() {
                tracing::warn!(header = c.id, error = %e, "the fan-mode change did not close its configuration window cleanly");
            }
        }
        written?;
        let read = self.ec_read(c.mode_reg)?;
        if read != wanted {
            return Err(io::Error::other(ChipError::Readback { reg: c.mode_reg, wrote: wanted, read }.to_string()));
        }
        Ok(())
    }

    /// nct6687d `nct6687_write_pwm` (non brute-force path, its default): open the fan
    /// configuration window, set the manual bit, write the duty and read it back, close the
    /// window. The first real write (lighting session 2) wrote the duty before the request
    /// and waited on 0xA01 for an acknowledgement the EC never gives, so it timed out.
    fn write_duty_percent(&mut self, channel: usize, percent: u8) -> io::Result<()> {
        let c = self.channel(channel)?;
        let reg = c.pwm_write_reg.ok_or_else(|| bad_channel(channel))?;
        let bit = c.mode_bit.ok_or_else(|| bad_channel(channel))?;
        let raw = ((u32::from(percent.min(100)) * 255 + 50) / 100) as u8;
        let _turn = self.turn()?;
        self.cfg_start()?;
        let written = self.write_inside_cfg(c.mode_reg, reg, bit, raw);
        // The window is always closed, even when the write inside it failed.
        let finished = self.cfg_finish();
        written?;
        finished
    }

    fn read_board_temp(&mut self, name: &str) -> io::Result<Option<f32>> {
        let Some(index) = BOARD_SENSORS.iter().position(|s| *s == name) else { return Ok(None) };
        let reg = TEMP_BASE_REG + 2 * index as u16;
        let _turn = self.turn()?;
        let whole = self.ec_read(reg)?;
        let half = self.ec_read(reg + 1)?;
        Ok(Some(f32::from(whole) + if half & 0x80 != 0 { 0.5 } else { 0.0 }))
    }

    fn mode_registers(&mut self) -> io::Result<Vec<(u16, u8)>> {
        let _turn = self.turn()?;
        Ok(vec![(MODE_REG, self.ec_read(MODE_REG)?), (SYS_MODE_REG, self.ec_read(SYS_MODE_REG)?)])
    }

    /// The engine reads "locked" whenever no window is open (see [`Nct6687::cfg_finish`]), so
    /// what says somebody is at work is an open window or a pending request.
    fn config_idle(&mut self) -> io::Result<bool> {
        let _turn = self.turn()?;
        Ok(self.ec_read(ENGINE_STS_REG)? & STS_PHASE == 0 && self.ec_read(COMMAND_REG)? & CMD_REQUEST == 0)
    }
}

#[cfg(test)]
mod tests {
    /// A `pub const ...: RegisterMap` that `MAPS` does not list is a table the fan-rule vectors
    /// cannot see (#507 review): read this file's own source and compare.
    #[test]
    fn every_register_map_is_in_maps() {
        let source = include_str!("chip.rs");
        let declared: Vec<&str> = source
            .lines()
            .filter_map(|line| line.strip_prefix("pub const "))
            .filter(|rest| rest.contains(": RegisterMap = "))
            .filter_map(|rest| rest.split(':').next())
            .collect();
        assert!(declared.len() >= 2, "the scan found the tables: {declared:?}");
        let maps_line = source
            .lines()
            .find(|line| line.starts_with("pub const MAPS:"))
            .expect("MAPS is declared");
        for name in &declared {
            assert!(maps_line.contains(name), "{name} is a RegisterMap that MAPS does not list");
        }
        assert_eq!(declared.len(), super::MAPS.len(), "MAPS lists exactly the declared tables");
    }

    use super::*;
    use crate::fakes::{FakeChip, FakeIsaLock};
    use crate::isa_lock::is_busy;
    use std::time::Duration;

    #[test]
    fn detects_the_chip_at_the_expected_base() {
        let chip = Nct6687::detect(FakeChip::new(MSI_ALT1_MAP), MSI_ALT1_MAP).unwrap();
        assert_eq!(chip.chip_name(), "NCT6687D-R @ 0xA20");
    }

    #[test]
    fn a_chip_at_the_second_port_is_found_there_and_not_at_the_first() {
        let err = Nct6687::detect_at(FakeChip::at_port(MSI_ALT1_MAP, SIO_PORT_ALT), MSI_ALT1_MAP, SIO_PORT)
            .err()
            .unwrap();
        assert!(matches!(err, ChipError::NotFound { port: SIO_PORT, .. }), "{err}");
        let chip =
            Nct6687::detect_at(FakeChip::at_port(MSI_ALT1_MAP, SIO_PORT_ALT), MSI_ALT1_MAP, SIO_PORT_ALT).unwrap();
        assert_eq!(chip.chip_name(), "NCT6687D-R @ 0xA20");
    }

    #[test]
    fn a_different_chip_is_not_found() {
        let err = Nct6687::detect(FakeChip::absent(MSI_ALT1_MAP), MSI_ALT1_MAP).err().unwrap();
        assert!(matches!(err, ChipError::NotFound { .. }), "{err}");
    }

    #[test]
    fn a_wrong_hardware_monitor_base_is_refused() {
        let err = Nct6687::detect(FakeChip::with_base(MSI_ALT1_MAP, 0xA30), MSI_ALT1_MAP).err().unwrap();
        assert!(matches!(err, ChipError::WrongBase { found: 0xA30, .. }), "{err}");
    }

    #[test]
    fn read_register_is_the_driver_read_and_writes_no_register() {
        let fake = FakeChip::new(MSI_ALT1_MAP);
        let mut chip = Nct6687::detect(fake.clone(), MSI_ALT1_MAP).unwrap();
        chip.ec_write(0xC40, 0x66).unwrap();
        let writes_before = fake.writes();
        assert_eq!(chip.read_register(0xC40).unwrap(), 0x66);
        assert_eq!(chip.read_register(0xC40).unwrap(), chip.ec_read(0xC40).unwrap());
        assert_eq!(fake.writes(), writes_before, "a read must not log a register write");
    }

    /// Another monitoring program on the same ports: whenever the lock is free just before this
    /// driver moves data, it selects its own register (0x1F0) first, as it may between any two
    /// port accesses.
    struct Rival {
        chip: FakeChip,
        lock: FakeIsaLock,
    }

    impl Rival {
        fn cut_in(&mut self, port: u16) -> io::Result<()> {
            if port == EXPECTED_HWM_BASE + 6 && !self.lock.held() {
                self.chip.write_port(EXPECTED_HWM_BASE + 4, EC_PAGE_SELECT)?;
                self.chip.write_port(EXPECTED_HWM_BASE + 4, 0x01)?;
                self.chip.write_port(EXPECTED_HWM_BASE + 5, 0xF0)?;
            }
            Ok(())
        }
    }

    impl PortIo for Rival {
        fn read_port(&mut self, port: u16) -> io::Result<u8> {
            self.cut_in(port)?;
            self.chip.read_port(port)
        }
        fn write_port(&mut self, port: u16, value: u8) -> io::Result<()> {
            self.cut_in(port)?;
            self.chip.write_port(port, value)
        }
    }

    fn beside_a_rival() -> (FakeChip, FakeIsaLock, Nct6687<Rival>) {
        let fake = FakeChip::new(MSI_ALT1_MAP);
        let lock = FakeIsaLock::default();
        let io = Rival { chip: fake.clone(), lock: lock.clone() };
        let chip = Nct6687::detect_at_with(io, MSI_ALT1_MAP, SIO_PORT, Box::new(lock.clone())).unwrap();
        fake.set_board_temp(0, 40.0);
        (fake, lock, chip)
    }

    #[test]
    fn another_program_cannot_get_between_a_select_and_its_data() {
        let (fake, lock, mut chip) = beside_a_rival();
        assert_eq!(chip.read_board_temp("board_temp0").unwrap(), Some(40.0), "read its own register");
        assert_eq!(chip.read_rpm(0).unwrap(), Some(900));
        chip.write_duty_percent(0, 50).unwrap();
        assert_eq!(fake.duty_raw(0), 128);
        assert!(fake.manual(0));
        chip.set_manual(0, false).unwrap();
        assert!(!fake.manual(0));
        assert_eq!(fake.register(0x1F0), 0, "nothing landed in the other program's register");
        assert!(!lock.held(), "every turn was given back");
    }

    #[test]
    fn a_busy_chip_is_an_error_with_no_port_write() {
        let fake = FakeChip::new(MSI_ALT1_MAP);
        let lock = FakeIsaLock::default();
        let mut chip = Nct6687::detect_at_with(fake.clone(), MSI_ALT1_MAP, SIO_PORT, Box::new(lock.clone())).unwrap();
        lock.set_other_holds(true);
        lock.clear_waits();
        let before = fake.port_writes();
        assert!(is_busy(&chip.read_rpm(0).unwrap_err()));
        assert!(is_busy(&chip.read_duty_percent(0).unwrap_err()));
        assert!(is_busy(&chip.read_manual(0).unwrap_err()));
        assert!(is_busy(&chip.read_board_temp("board_temp0").unwrap_err()));
        assert!(is_busy(&chip.write_duty_percent(0, 50).unwrap_err()));
        assert!(is_busy(&chip.set_manual(0, true).unwrap_err()));
        assert_eq!(fake.port_writes(), before, "not one port was written");
        assert_eq!(lock.waits(), vec![Duration::from_millis(100); 6]);
    }

    #[test]
    fn a_handback_waits_two_seconds_once_and_then_writes_anyway() {
        let fake = FakeChip::new(MSI_ALT1_MAP);
        let lock = FakeIsaLock::default();
        let mut chip = Nct6687::detect_at_with(fake.clone(), MSI_ALT1_MAP, SIO_PORT, Box::new(lock.clone())).unwrap();
        chip.write_duty_percent(0, 50).unwrap();
        chip.write_duty_percent(1, 50).unwrap();
        lock.set_other_holds(true);
        lock.clear_waits();
        chip.set_manual(0, false).unwrap();
        chip.set_manual(1, false).unwrap();
        assert!(!fake.manual(0) && !fake.manual(1), "both fans are back with BIOS");
        assert_eq!(lock.waits(), [Duration::from_secs(2), Duration::from_millis(100)], "8 fans do not wait 16 s");
    }

    #[test]
    fn detect_takes_its_turn_and_still_opens_a_chip_another_program_keeps() {
        let fake = FakeChip::new(MSI_ALT1_MAP);
        let lock = FakeIsaLock::default();
        lock.set_other_holds(true);
        Nct6687::detect_at_with(fake, MSI_ALT1_MAP, SIO_PORT, Box::new(lock.clone())).unwrap();
        assert_eq!(lock.waits(), [Duration::from_secs(2)], "a handback needs the chip opened");
    }

    #[test]
    fn controllable_flags_follow_the_registers() {
        assert!(MSI_ALT1_MAP.channels.last().map(|c| !c.controllable()).unwrap_or(false));
        assert!(DEFAULT_MAP.channels.iter().all(Channel::controllable));
    }
}
