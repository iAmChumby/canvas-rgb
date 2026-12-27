// Mirrors crates/canvas-proto/src/tauri.rs. Spine file: edit only through the spine owner.
export const CMD_GET_API_CONFIG = "get_api_config";
export const CMD_OPEN_LOGS_FOLDER = "open_logs_folder";
export const EVT_NAVIGATE = "canvas://navigate";
export const EVT_STATE_CHANGED = "canvas://state-changed";
export const CMD_UPDATE_STATE = "update_state";
export const CMD_UPDATE_CHECK_NOW = "update_check_now";
export const CMD_UPDATE_INSTALL = "update_install";
export const CMD_UPDATE_CANCEL = "update_cancel";
export const CMD_UPDATE_LATER = "update_later";
export const CMD_UPDATE_SKIP = "update_skip";
export const CMD_UPDATE_UNSKIP = "update_unskip";
export const CMD_UPDATE_SET_AUTO = "update_set_auto";
export const CMD_UPDATE_DISMISS_UPDATED = "update_dismiss_updated";
export const EVT_UPDATE_STATE = "canvas://update-state";
export const AFTER_UPDATE_ARG = "--after-update";
export const TRAY_PREFS_FILE = "prefs.json";
export const EDITOR_PAGES = ["scenes", "effects", "devices", "fans", "settings", "updates"] as const;
