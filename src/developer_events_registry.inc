// Append explicitly named event types, with an opt-in bit for each supported
// surface: Settings, CLI read, MCP read, developer stream, webhook routing.
// These compile-time bits are upper bounds, not approval or runtime capability.
PRESSENSE_DEVELOPER_EVENT(PresenceAway, "presence.away.confirmed", 1, 1, 1, 1, 1)
PRESSENSE_DEVELOPER_EVENT(PresenceReturn, "presence.return.confirmed", 1, 1, 1, 1, 1)
PRESSENSE_DEVELOPER_EVENT(DisplayWillRun, "display.action.will_run", 1, 1, 1, 1, 1)

// Desktop owner events. Native helper never emits these over PSE1.
PRESSENSE_DESKTOP_DEVELOPER_EVENT(HdrPreferenceWillChange, "display.hdr.preference.will_change", 1, 1, 1, 1, 1)
PRESSENSE_DESKTOP_DEVELOPER_EVENT(HdrPreferenceChanged, "display.hdr.preference.changed", 1, 1, 1, 1, 1)

// Abstract native actions, not a claim the platform supports any given action.
PRESSENSE_DEVELOPER_ACTION(Sleep, "sleep")
PRESSENSE_DEVELOPER_ACTION(Wake, "wake")
PRESSENSE_DEVELOPER_ACTION(SaverStart, "screensaver_start")
PRESSENSE_DEVELOPER_ACTION(SaverDismiss, "screensaver_dismiss")
PRESSENSE_DEVELOPER_ACTION(ShadeApply, "shade_apply")
PRESSENSE_DEVELOPER_ACTION(ShadeRestore, "shade_restore")
