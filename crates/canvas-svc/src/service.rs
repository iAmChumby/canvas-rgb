//! The service core: owns the fan controller, the OpenRGB supervisor and the daemon
//! supervisor, runs the 1 Hz tick, and answers pipe requests.

use crate::daemon::{DaemonAction, DaemonSupervisor};
use crate::fan_test_ticket::FanTestTicket;
use crate::fans::{FanController, FanError, TestAnswer};
use crate::openrgb::OpenRgbSupervisor;
use crate::update_install::UpdateInstaller;
use canvas_proto::api::error_codes;
use canvas_proto::fans::{FanTestAction, FanTestAnswer};
use canvas_proto::pipe::{PipeRequest, PipeResponse, PROTOCOL_VERSION};
use std::sync::Arc;
use std::time::Instant;

/// A power notification the SCM sends the service (`SERVICE_CONTROL_POWEREVENT`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PowerEvent {
    Suspend,
    Resume,
}

pub struct Core {
    pub fans: FanController,
    pub openrgb: OpenRgbSupervisor,
    pub daemon: DaemonSupervisor,
    /// Installs signed updates (#43). `None` when the machine home is not secured: updates are refused.
    pub updates: Option<Arc<UpdateInstaller>>,
    /// Single-use administrator ticket checker for `PipeRequest::FanTest { action: Start }` (#1173).
    /// `None` fails closed: no start is accepted.
    pub fan_test_ticket: Option<Arc<dyn FanTestTicket>>,
}

fn error(code: &str, message: impl Into<String>) -> PipeResponse {
    PipeResponse::Error { code: code.into(), message: message.into() }
}

fn fan_error(e: FanError) -> PipeResponse {
    match e {
        FanError::Validation(m) => error(error_codes::VALIDATION, m),
        FanError::NotFound(m) => error(error_codes::NOT_FOUND, m),
        FanError::Unavailable(m) => error(error_codes::SERVICE_UNAVAILABLE, m),
        FanError::Conflict(m) => error(error_codes::CONFLICT, m),
        FanError::Store(s) => error(error_codes::INTERNAL, s.to_string()),
    }
}

fn ok_or(result: Result<(), FanError>) -> PipeResponse {
    match result {
        Ok(()) => PipeResponse::Ok,
        Err(e) => fan_error(e),
    }
}

impl Core {
    pub fn new(fans: FanController, openrgb: OpenRgbSupervisor, daemon: DaemonSupervisor) -> Self {
        Self { fans, openrgb, daemon, updates: None, fan_test_ticket: None }
    }

    /// One pass per second. The fan loop and the OpenRGB supervisor run whether or not a
    /// daemon or tray is connected.
    pub async fn tick(&mut self, now: Instant) {
        self.fans.note_daemon_beat(self.daemon.last_beat());
        self.fans.tick(now);
        if self.fans.take_resumed() {
            // The wake is not a heartbeat: the daemon has not said it is up, so this only moves
            // its clock (#163).
            self.daemon.refresh_heartbeat(now);
            // A wake with no power event restarts the color watch too (#947).
            self.openrgb.on_resume(now);
        }
        let action = self.daemon.tick(now);
        // In the same pass as any launch the tick made, and before the new daemon can be
        // answered: the hold follows the mode that launch was decided in (#577).
        self.fans.sync_hold(self.daemon.start_decision().0, now);
        if action == DaemonAction::WriteBlack {
            // Not "whoever is listed right now": the same wait for detection as the boot color.
            self.openrgb.request_black(now);
        }
        let connected = self.daemon.is_connected(now);
        let boot = self.fans.boot_color();
        self.openrgb.tick(now, connected, boot).await;
    }

    /// A suspend or resume from the SCM. A resume also gives the daemon a fresh heartbeat clock:
    /// `Instant` may have counted the sleep, and a heartbeat hours old is not a crash. That clock
    /// is a refresh, not a heartbeat: the daemon has not beaten, so it keeps the grace it had and
    /// nothing is measured (#163). The OpenRGB supervisor's watch window starts again too, so a
    /// sleep does not end it early.
    pub fn on_power(&mut self, event: PowerEvent, now: Instant) {
        match event {
            PowerEvent::Suspend => self.fans.on_suspend(),
            PowerEvent::Resume => {
                self.fans.on_resume(now, "power event");
                self.daemon.refresh_heartbeat(now);
                self.openrgb.on_resume(now);
            }
        }
    }

    /// Writes BIOS on every header and stops the OpenRGB server. Called on stop and shutdown.
    pub fn shutdown(&mut self, reason: &str) {
        self.fans.restore_all(reason);
        self.daemon.stop();
        self.openrgb.stop(reason, self.daemon.before_openrgb_stop());
        // A clean SCM stop (Stop, Shutdown and PreShutdown all come here) leaves no marker,
        // so the next start does not read a false Unknown.
        self.daemon.mark_service_stopped();
    }

    /// Answers one request. Every fan value is validated before anything is written.
    pub fn handle(&mut self, request: PipeRequest, now: Instant) -> PipeResponse {
        match request {
            PipeRequest::Hello { protocol, .. } => {
                if protocol != PROTOCOL_VERSION {
                    return error(
                        error_codes::VALIDATION,
                        format!("protocol {protocol} is not supported; the service speaks {PROTOCOL_VERSION}"),
                    );
                }
                let (start_mode, last_exit) = self.daemon.start_decision();
                PipeResponse::Hello {
                    protocol: PROTOCOL_VERSION,
                    service_version: env!("CARGO_PKG_VERSION").into(),
                    start_mode,
                    last_exit,
                    safe_start: self.daemon.safe_record(),
                }
            }
            PipeRequest::Heartbeat => {
                self.daemon.on_heartbeat(now);
                PipeResponse::Ok
            }
            PipeRequest::FanStatus => PipeResponse::FanStatus { status: self.fans.status() },
            PipeRequest::GetFanConfig => PipeResponse::FanConfig { config: self.fans.config().clone() },
            PipeRequest::SetHeaderMode { header, mode } => ok_or(self.fans.set_header_mode(&header, mode, now)),
            // Issue #146: the owner's word on whether a header is on this board. `Some(false)`
            // releases the header to BIOS, `Some(true)` says "show anyway", and `None` takes
            // the word off, so the board table decides again.
            PipeRequest::SetHeaderAvailability { header, available } => match available {
                Some(available) => ok_or(self.fans.set_header_override(&header, available)),
                None => ok_or(self.fans.clear_header_override(&header, now)),
            },
            PipeRequest::SetGpuFansWithoutBoard { enabled } => ok_or(self.fans.set_gpu_fans_without_board(enabled, now)),
            PipeRequest::SetProfile { name } => ok_or(self.fans.set_profile(&name, now)),
            PipeRequest::PutProfile { profile } => ok_or(self.fans.put_profile(profile, now)),
            PipeRequest::DeleteProfile { name } => ok_or(self.fans.delete_profile(&name)),
            PipeRequest::PutFanConfig { config } => ok_or(self.fans.put_config(config, now)),
            PipeRequest::OpenRgbState => PipeResponse::OpenRgb {
                state: self.openrgb.pipe_state(),
                port: self.openrgb.port(),
            },
            PipeRequest::RestartOpenRgb => {
                self.openrgb.restart("requested over the pipe", self.daemon.before_openrgb_stop());
                PipeResponse::Ok
            }
            PipeRequest::SetBootColor { color } => ok_or(self.fans.set_boot_color(color)),
            // #1146: a failed CPU sensor takes away the fan test's stop for a hot CPU.
            PipeRequest::FailSensor { failed: true, .. } if self.fans.test_active() => {
                fan_error(FanError::Conflict("A fan test is running. Try again when it ends.".into()))
            }
            PipeRequest::FailSensor { source, failed } => {
                self.fans.set_sensor_failed(source, failed);
                PipeResponse::Ok
            }
            PipeRequest::DaemonQuitting => {
                self.daemon.on_quitting();
                PipeResponse::Ok
            }
            // #949: the tray asks after the person quit and opened the app again. The pipe
            // server has already checked the console session; this ends the quit only.
            PipeRequest::StartDaemon => match self.daemon.start_daemon_again(now) {
                Ok(()) => PipeResponse::Ok,
                Err(why) => error(error_codes::SERVICE_UNAVAILABLE, why),
            },
            // #577: the pipe server has already checked that this came from the launched
            // daemon. The mode is persisted, the fan hold is set or cleared, and the daemon is
            // killed on purpose and relaunched in the new mode. It never sends DaemonQuitting.
            PipeRequest::EnterSafeStart | PipeRequest::LeaveSafeStart => {
                let mode = if matches!(request, PipeRequest::EnterSafeStart) {
                    canvas_proto::api::SafeStartMode::Safe
                } else {
                    canvas_proto::api::SafeStartMode::Normal
                };
                // The mode already in force changes nothing: no restart, and the streak stays.
                if mode == self.daemon.start_decision().0 {
                    return PipeResponse::Ok;
                }
                if let Some(book) = self.daemon.book_mut() {
                    book.set_user_choice(mode, &crate::safe_start::stamp_now());
                }
                self.fans.sync_hold(self.daemon.start_decision().0, now);
                self.daemon.restart_in_new_mode(now);
                PipeResponse::Ok
            }
            // The pipe server answers this one itself: it reads a file as the client and blocks, which
            // must not happen under the core lock.
            PipeRequest::InstallUpdate { .. } => error(error_codes::INTERNAL, "InstallUpdate is answered by the pipe server"),
            // #1173: admitted only from the launched daemon by the pipe server. `Start` consumes a
            // fresh administrator ticket before `test_start` touches anything.
            PipeRequest::FanTest { action } => match action {
                FanTestAction::Start => {
                    let Some(tickets) = self.fan_test_ticket.as_ref() else {
                        return error(
                            error_codes::UNAUTHORIZED,
                            "Start the fan test from the app so Windows can ask for permission first.",
                        );
                    };
                    if let Err(reason) = tickets.consume() {
                        tracing::warn!(reason = %reason, "fan test start refused: ticket check failed");
                        return error(error_codes::UNAUTHORIZED, reason);
                    }
                    ok_or(self.fans.test_start(now))
                }
                FanTestAction::RunNext => ok_or(self.fans.test_run_next(now)),
                FanTestAction::Answer { answer } => {
                    let answer = match answer {
                        FanTestAnswer::CpuCooler => TestAnswer::CpuCooler,
                        FanTestAnswer::CaseFan => TestAnswer::CaseFan,
                        FanTestAnswer::PumpOrRadiator => TestAnswer::PumpOrRadiator,
                        FanTestAnswer::Nothing => TestAnswer::Nothing,
                        FanTestAnswer::NotSure => TestAnswer::NotSure,
                        FanTestAnswer::SomethingSlowed => TestAnswer::SomethingSlowed,
                    };
                    ok_or(self.fans.test_answer(answer, now))
                }
                FanTestAction::Cancel => {
                    self.fans.test_cancel(now);
                    PipeResponse::Ok
                }
            },
        }
    }
}
