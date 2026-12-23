# Changelog

Every change people using canvas-rgb can notice is listed here. The format follows
[Keep a Changelog](https://keepachangelog.com), and versions follow
[Semantic Versioning](https://semver.org). How versions are chosen: [docs/releasing.md](docs/releasing.md).

## [Unreleased]

## [0.24.0] - 2026-12-23

### Added

- Importing a config now brings back its fan profiles, the active one and the hot limits, and says when it could not. An export made before 0.23.0 holds no fan settings, so importing one leaves your fans as they are. (#862)

### Changed

- Devices is new: one line per light, ARGB headers and the devices on them included, with its name, its LEDs, one status and a Blink key to find it on your desk. (#715)
- Everything you set once is under the Details key on a row: name, layout, direction, where the light starts, white balance and a header's setup. (#715)
- Undo and "Why isn't my device here?" are in the top bar of Devices, above the list in a narrow window; hubs that share a name are listed by zone, and the list keeps its order while you are on it. (#715)
- "Runs the other way" on a device of an ARGB header now keeps its LED 1 where it is. (#715)
- On a page that says it may be out of date, Try again now shows that it is working and says when it failed again. (#715)
- The effects library keeps its previews between starts, and draws again only the effects that changed. (#716)
- The stack builder's Undo and Redo keys sit at the top of the page, beside Revert and Save. (#797)
- When something fails, the message now stands beside the button or control that failed, with what to do next, instead of a note in the corner. Saving a stack while you keep editing now shows one message, not two. (#798)
- The app, the command line and the documentation use US spelling ("color", "license", "canceled"). (#800)
- The smallest labels and the code editor's text are a touch larger (14 px). (#883)

### Fixed

- While an effect is moving, the MonsGeek keyboard lights again within a few seconds if it drops out of canvas-rgb's lighting mode while staying connected. (#309)
- After you drop a group or a light by its grip, no tooltips pop up over the row until you move the pointer elsewhere or use the keyboard. (#384)
- A pause or resume from the app that finishes saving as the PC goes to sleep no longer turns the lights back on, and a first setup that runs a second time keeps the header sizes you have set. (#473)
- Leaving Displays or Peripherals with edits that are not saved now asks whether to save them, and leaving the ARGB header setup halfway asks whether to stay or leave. (#473)
- Edits made while a save is still running are no longer lost: they stay on screen and marked unsaved, and the app says when that kept a page open. Back and closing the window now ask about a typed number that is not entered yet, and quick changes on Settings are all saved. (#473)
- A change that could not be saved no longer shows as made: settings, lighting, effect favorites and values, header sizes and fan settings stay as they were, and a half-done import is shown as it is. (#473)
- Notifications, tooltips and the effect code editor use the app's own fonts, and the browser's default selection and placeholder colors now follow the theme. (#714)
- Blink and Find LED are off where canvas-rgb cannot flash a light (the controller's stick rings) and say why; a refused flash leaves the other lights as they are. (#715)
- Effect tiles now say whether they are waiting, loading or could not load, show a fuller frame for an effect that opens on black, and are marked Dark when the whole picture is dark. (#716)
- When a save or a read fails, Copy error and the command line now include the underlying error, so a problem report names the cause. (#794)
- The pointer hand shows on links only, and every key now changes while it is pressed. (#795)
- In the stack builder, layer keys no longer cover layer names, and the preset name field is wide enough to type in. (#797)
- The stack builder's preview no longer disappears on a tall, narrow window. (#797)
- A refused Pause or Resume names the key you pressed, stays when Escape closes a list, and returns the keyboard to that key. (#798)
- A group's brightness slider on the Scenes page has its word beside it. (#799)
- A missing device now has a way to help: Devices and the command palette open the checklist, which can rescan and links to OpenRGB's device list; its support template link opens again. (#800)
- Effect tiles keep their names whole on a narrow window, and a breathing effect's still tile is no longer dim. (#800)
- A failed save now says in plain words what was not saved and what to do next, without the Windows error code. (#801)
- Renaming a scene from the bar at the top: "Scene name" now sits beside the field. It was drawn above it, cut off against the top of the window, and it pushed the "Scenes" title up. (#816)
- Importing a config no longer brings back the welcome screen, runs the first-run setup again or shows notices you had dismissed. The line that says what the import did now wraps inside its card. (#864)
- "Black on lock and monitors off" keeps the lights black until you unlock or the monitors are on again. Monitors off was never noticed before. The controller stick rings keep their color, also through sleep and shutdown. (#875)
- The audio source list shows your sound devices by name instead of a long code. One you picked and then unplugged stays in the list as not connected, and Settings says what is used until it returns. (#878 #880)
- A long name in a drop-down list wraps and stays inside a narrow window. (#878)
- Tooltips are drawn by the app, in its own type and theme, instead of by Windows; cut names show in full on hover or keyboard focus. (#882)
- The editor's own screens now replace the framework's plain ones when a page or the editor crashes, or an address has no page. (#886)
- A menu or prompt that has just appeared answers a click outside it and Escape at once. (#886)
- In the stack builder, Ctrl+Z and the other keys work in a narrow window, and the numbers beside the sliders sit in the middle of their boxes. (#886)
- A settings, effect, fan or device pane that has more than it shows can be scrolled from the keyboard, and more of each fits at 1280x860 and 1440x900. (#886)
- The pattern editor's Spin slider no longer runs under its speed figure on a narrow window. (#886)
- The tooltips on the effect preview's pause key and the stack builder's layer keys stay inside their column, so it no longer scrolls sideways. (#886)
- Closing the window, choosing Quit from the tray, or pressing Update now with unsaved changes now asks first: Save, Discard or Keep editing. (#889)

## [0.23.0] - 2026-12-22

### Added

- The `canvas-rgb` command line now has a command for every operation of the app's API, so a script or an agent can drive the app without the editor. (#831)
- Lights and devices: find a device, set its zone lengths and white balance, name, reverse, flash or delete a light, say whether a part is a fan or a strip, and set up chains. (#831)
- Scenes and effects: rename, copy and order scenes and their groups; edit, preview and draft effects; set starting values and favourites; save stacks and patterns. (#831)
- Fans, displays, peripherals and audio: fan headers, curves, limits and profiles, numeric displays, mouse and controller settings, and the audio source with its live test. (#831)
- `canvas-rgb preview` reads the live previews: the colour of every LED, and pictures of the scene or one group saved as PNGs. (#831)
- Settings, brightness and warmth, safe start, hardware notes, first-run setup and the diagnostics bundle from the command line. (#831)

### Fixed

- Two fan temperature limits set one right after the other are both kept. (#831)
- A config export made while the fan service runs now carries the settings of every fan profile. Before, it carried only their names. (#835)
- The live preview picture is back: the Effects page shows the playing effect live again, and the stack builder shows its stack. (#837)
- On the Devices page, picking Fan, Strip or Other for a part of a chain works: the choice is saved and the part's lights follow its new shape. (#845)
- The boot colour in Settings works: the lights hold it from the moment the PC starts until canvas-rgb connects. Before, it was saved and never used. (#847)
- Deleting an imported effect removes its starting values and its favourite too, so the same file imported again starts fresh. (#851)
- Importing a new version of an effect over the old one no longer fails now and then with "Access is denied". (#853)
- An agent run (`--run`) leaves alone what you changed since the run saved it, and any effect file the library cannot show. Commands of one run sent at the same time are all kept in its record. (#856 #860)

### Security

- The command line and the tray never send the API token through a proxy set in `HTTP_PROXY` or `ALL_PROXY`. (#855)

## [0.22.0] - 2026-12-14

### Added

- Alt+letter presses the keys of every confirm prompt: deleting a fan profile, an effect, a pattern or a file that did not load, replacing an imported effect or a saved stack, removing a device, and stopping a display. (#723)
- When two open prompts share a letter, Alt+letter presses only the newest one's key. (#723)
- Dialogs underline a letter on their main keys while Alt is held, and Alt+letter presses that key: light setup, making a new effect, the area picker, a group's sheet and the setup checklist. (#796)
- Updates: Cancel download stops a download in progress; the version stays on offer, and Update now starts it again from the beginning. (#752)
- Lists take one Tab stop: the scene keys and the Effects gallery are crossed with the arrow keys, and looking around never changes anything. (#723)
- The code editor now keeps what you type and offers it back after the app closes or crashes. (#740)
- Move up and Move down keys on each device row in a group. (#724)
- A number box beside the header-length slider, so an exact LED count can be typed. (#715)
- Devices keeps the last LED order and white balance change: Undo, or Ctrl+Z, puts it back, and says so when the light changed somewhere else. (#715)
- Press F6 or Shift+F6 to move between the pages rail, the effect gallery and the inspector, and Tab's first stop is now a Skip to workspace link. (#723)
- Press F6 or Shift+F6 on the Scenes page to move between the pages rail, the scene strip, the groups and the open group sheet. (#723)
- The setup checklist's lights row offers Check again while SignalRGB holds the lights, and ticks when the re-read clears it. (#717)

### Changed

- A device inside a group moves with Ctrl+Arrow on its grip too; a bare arrow moves nothing. (#723)
- Ctrl+Arrow moves a scene group, an effect layer or a pattern frame; a bare arrow no longer moves anything. Layer rows and the frame strip take one Tab stop, and the arrow keys move between them. (#723)
- One Tab stop for the stack builder's library, the Fans table rows and the peripheral keys: the arrow keys move inside each, and looking around changes nothing. (#723)
- Making a group is now one page: pick devices (several at once), the name comes prefilled, the effect playing now is preselected, and nothing is created until Create group; Cancel leaves the scene untouched. (#751)
- Adding devices to a group now picks several at once with a count, then one "Add N devices" key; unassigned devices are listed first. (#751)
- The "+" key in the scene strip now makes a new empty scene, as its name says; duplicating the playing scene is still in the scene menu. (#751)
- The pattern editor's exit key says Close, the same word the effect editor uses. (#731)
- The Next key in the scene group sheet sits at the sheet's right edge. (#749)
- A stack is explained where it first appears: a set of effect layers that play together. (#731)
- The effect controls are headed "Starting values", and a readout above them shows what each group of the playing scene actually runs where it differs. (#741)
- The effect preview says whether it is live or not. (#741)
- The fade pace is named by what the fade does: Even, Slow start, Slow end, Slow both ends. (#731)
- The colour picker sits with the paint keys instead of at the far end of the row. (#742)
- Help & About names the local program "the service" everywhere, says which layer a last run failed in, and gives the in-app release notes no external-link arrow. (#730 #746)
- The restart key on Help & About names canvas-rgb, stays busy until the mode actually changes, and reports a failure in plain words beside the key instead of a raw route in a corner toast. (#730 #733 #739)
- Try again in "Why isn't my device here?" re-reads from the background service, is busy while it does, and shows when it last checked. (#739)
- Outside the tray, the logs key keeps its name "Open logs folder" with "Tray app only" beside it, and tray-only notes are no longer styled as errors. (#733 #735)
- The Docs key on Help & About is now "Developer docs", because the docs site is developer material. (#748)
- Scenes: Ctrl+Left and Ctrl+Right move a scene key, and the plain arrows move between keys. Each key shows a grip you can drag, and a key you press says it is working until the switch lands. (#723 #739 #742)
- Displays: a fan-speed display no longer offers a temperature unit or decimals, and its blink threshold reads RPM. (#738)
- Displays: the source called "Set by API" is now "Set by another app". (#730)
- Displays: Save and the "Unsaved" word stand under the settings they save. (#754)
- Displays: "Blink at" is a check box, so it no longer looks like it applies at once. (#740)
- Displays: a failed save's message appears under the card's head, starting with "Save failed". (#736)
- Peripherals: the page says "peripheral" everywhere, and the read switch is called "Reading". (#731)
- Peripherals: pending edits read as "edits not sent", so "Change" means only the write permission. (#731)
- Peripherals: after Apply, a line at the device head says the settings were written, until the next read. (#736)
- There is one Pause lights key, in the top bar; the rail deck's second Pause key is gone. (#739 #756)
- One fault, one phrase: the engine is "not answering" in the strip and the rail alike. (#731)
- The rail's help entry reads "Help and About". (#732)
- The setup notice spells out addressable RGB (ARGB) headers. (#730)
- Trying an effect on the lights now says so, instead of calling it a draft. (#731)
- The code editor's exit button says Close, and its settings panel says Effect settings. (#731 #733)
- The category chips on the Effects page combine instead of replacing each other. (#746)
- The New effect key shows a caret, so it reads as a menu. (#746)
- A new effect has one Name: type it in the Name field (or edit the `<title>` in the code) and the file name under it is worked out from that name, so the name you typed is the name in the library. (#731)
- The stack builder's Try states use one name: "Trying on the lights" and "On the lights" (#731).
- The stack builder's Save says it puts the stack on the lights, and the stage foot names what is running there (#740).
- The tray uses the same words as the editor: "Pause lights", "Resume lights", "Fan control". (#753)
- Tray items that only open a page no longer end in an ellipsis. (#753)
- Name boxes show a label and save when you click away. (#744, #715)
- Switches say On or Off beside them. (#715)
- Light setup keeps all three steps visible; a mirrored header's Count step is marked skipped. (#749)
- Back in light setup is at the top left, not in the footer. (#749)
- The check step's key is Save on both branches, and Close after saving. (#733)
- Marking a header empty asks first, and says how many lights it affects. (#737)
- Pattern editor: the shape, first LED and Reverse keys are now one group that says it changes the light at once, their changes count as unsaved, and Undo takes them back. (#740)
- The LED order control has a handle you can see and drag, an "LED 1" readout with minus and plus keys, and a worded Identify key instead of two unlabelled glyphs. (#715)
- Lights that belong to no group are called Unassigned everywhere. (#731)
- Undo now names the step it takes back, and the Undo and Redo keys show their shortcuts. (#737)
- The Scenes header shows the counts instead of naming the scene a third time. (#756)
- Effect keys show a caret, and device names are set in the body face. (#746, #749)
- "Continue" on the first screen is now "Continue to setup" (#733)
- The first screen and the setup checklist count "devices", the app's one noun (#731)
- The ways out of the first-run screens keep their places and name what they do (#750)
- The setup checklist keys say whether they return next launch or finish setup for good, and the last one is "Finish setup" (#750, #733)
- Dialogs work with Alt+letter keys: in the name prompt, Alt+S saves and Alt+C cancels; the unsaved-changes prompt and the effect editor's dialogs and code toolbar answer Alt+S, Alt+D, Alt+K, Alt+R and Alt+C. Only the open dialog answers, and the letters are underlined while Alt is held. (#723)
- Fan curve points and the "don't exceed" line have larger grab areas (28 px), and the point nearest the pointer wins when two overlap. (#725)
- The Fans page says "Select headers…", "lowest speed" and "Lowest speed off" in place of "Tick" and "floor", and a bulk report names "the fan service" instead of "the daemon". (#730, #731)
- Fixed duty is labelled "Set to …" and the measured figure "Running at …", so the request and the reading read apart. (#731)
- Saving a fan profile now leaves a persistent "Saved" beside the profile keys until the next change, instead of only a three-second toast. (#736)

### Fixed

- Updates: the moving bar is visible in the light theme. (#752)
- Updates: the note beside a greyed-out Skip keeps a line of its own, so it never pushes another key onto a new row. (#738)
- Alt+letter typed inside a text field stays in the field instead of pressing a dialog's key. (#796)
- Updates: the page title says what is really happening (checking, a failed check, a failed download check, a failed install) instead of "Up to date". (#752)
- Updates: the progress bar no longer reads full while the download is checked, Windows is waiting, or the install runs, and an unknown size shows a moving bar. (#752)
- Updates: the Update key shows it is busy while an update runs. (#739)
- Updates: a snoozed update says it is snoozed, on the Updates page and in Settings. (#752)
- Updates: a failed check or a failed download check says the cause and the next step, and the key says Try again. (#752)
- Updates: a greyed-out Skip says why beside it. (#738)
- Updates: the download key no longer prints a percentage that can disagree with the bar under it. (#752)
- Updates: the Windows permission sentence is said once. (#752)
- Scenes: the effect picker counts a stack's HTML layers (also when the scene names the stack by its name, in any capitals) and refuses it when the scene has no HTML runtimes left, instead of allowing it and failing at save; while the stacks cannot be read, HTML choices wait or say the HTML use is unknown instead of guessing. (#717)
- Effects: the phone's "New HTML effect" chooser keeps the keyboard inside it and closes with Escape. (#717)
- Stack builder: the stage removes a picked layer only with Ctrl+Delete, so one key cannot throw a layer away. (#717)
- The effect editor's unsaved-changes prompt asks the same question as the stack and pattern editors. (#717)
- Scenes: the group and device handles are drag handles with the grab cursor and no press look, so a click no longer reads as a broken key. (#717)
- Stack builder: the library search keeps a visible "Search effects" or "Search masks" caption while you type. (#717)
- Displays: a failed save now offers Try again on the error line itself. (#717)
- A one-LED light is now described as "1 LED", not "1 LEDs". (#717)
- Peripherals: a setting the device did not report now says "not read" beside the dash. (#717)
- "Why isn't my device here?" on Fans and Peripherals now opens the Help checklist. (#717)
- Connection state on Devices and Peripherals rows now carries a symbol as well as colour. (#717)
- Fans: a curve drag interrupted by switching windows now stops cleanly. (#717)
- The setup checklist now says whether to quit SignalRGB's app, stop its service, or both. (#717)
- Number fields now say the valid range when a typed number is outside it. (#717)
- Effects: an effect file that is not plain text now says so in plain words and how to fix it, instead of naming its encoding. (#730)
- Displays: when saving or stopping a display fails, the message says in plain words that Windows would not let canvas-rgb write its settings, and what to press next, instead of a raw system error. (#730)
- Effects: when an effect's file cannot be read, the message says why (another program may be using it, or the app may not be allowed to open it) and what to do. (#730)
- A scene row's key is named by its group first ("Gaming, edit group"), so voice control can say what is on the row. (#729)
- The stack builder's library tile says "New HTML effect", the name of what it opens. (#731)
- A new effect's Name box has a visible "Name" caption, and a name with `&` or `<` in it shows in the library exactly as typed. (#731)
- Colour pickers: pressing Escape now backs out of the change instead of saving the colour you were still picking; the Boot colour in Settings keeps its old value. (#719)
- Fans: a speed the chip did not report says "speed not read" beside the dash, and the dash is no longer a Tab stop. (#723 #747)
- Scenes: tabbing through the effect picker no longer changes the lights; "Preview as I move" turns that on when you want it. (#723)
- Effect code editor: Save keeps the values set in the Properties panel as the effect's starting values. (#720)
- Effect code editor: Save now says it plays the effect on every group of the scene, and Save without playing writes the file and leaves the lights as they are. (#720)
- Fans: a profile that fails to save now says so under the Save key, naming the profile, instead of looking saved. (#721)
- Devices: the LED strip preview no longer runs into the LED count beside it on narrow rows. (#715)
- Devices: the white balance key is called White balance, with a round colour dot and a chevron that says it opens a panel. (#715)
- Devices: the white balance panel says that a track saves as it moves, and its key is called Close. (#715)
- Devices: dragging a white balance track changes the lights as it moves, not only when it is released. (#715)
- Devices: the white balance panel can put white on the lights while you compare, and takes it off when it closes. (#715)
- Devices: a light row has one direction control, "Runs the other way", instead of a second one inside the LED diagram. (#715)
- Devices: a light with one LED no longer shows LED-order and direction controls that do nothing. (#715)
- Devices: the direction switch and the shape keys move as soon as they are pressed, and go back if the change fails. (#739)
- Devices: renaming a light finishes when you click elsewhere, not only on Enter. (#715)
- Devices: a device's detail line reads "DRAM · ENE" instead of adapter ids and an index. (#715)
- Devices: a device that drops off says what to check, and its return is marked "Back just now". (#741)
- Devices: "Why isn't my device here?" opens the checklist itself. (#748)
- Devices: the setup flow's last key is called Close. (#733)
- The colour picker's hex field now shows the format it expects and explains a mistyped colour instead of only turning its border red. (#744 #745)
- Status marks on Updates, Settings and Help now use a different symbol per state, so they read without colour alone; a failed update is outlined in red. (#728)
- Settings now shows that changes save automatically, with a brief Saved note when a save lands. (#740)
- A save error in Settings now appears in the card of the control that failed, beside it. (#736)
- With no boot colour set, Settings now shows None instead of black, and says why Clear is unavailable. (#745)
- Export and Import in Settings now say they cover everything, and an import says what it replaced. (#733)
- While the audio source is waiting for its device, Settings now shows those words instead of a blank bar. (#734)
- In a browser, the update controls in Settings now say update checks run in the tray app only, and the experimental builds switch is off too. (#738)
- Brightness now lives only on the shell's fader; the duplicate slider in Settings is gone. (#756)
- Menus opened from a key take the keyboard, move between their items with the arrow keys, and give the keyboard back when they close. (#722)
- On a phone, the fan editor has a Back to headers key, closes on Escape, and returns you to the fan you opened. (#722)
- The light setup flow takes the keyboard when it opens, keeps Tab inside, and gives it back to the Set up key when it closes. (#722)
- The stack name prompt and the phone's code view close on Escape from any control, keep Tab inside, and return the keyboard to the key that opened them. (#722)
- The setup checklist on a phone gives the keyboard back to its Setup key when it closes. (#722)
- Help & About keeps the real error when a read fails, no longer blames canvas-rgb while it is connected, and no longer leaves a loading skeleton in the System report header after a failure. (#734 #735)
- A failed credits read says what could not be loaded and offers Try again, and a credit link the system refuses to open says so. (#730 #736)
- Report issue stays usable when the system report has not loaded, and says so when the browser cannot open the issue link. (#736 #738)
- The page shown when canvas-rgb is not answering gives its advice as plain words, not a green success tick. (#735)
- Keyboard focus is easy to see everywhere: the ring keeps its strength whatever colour the lights are showing, text and number fields keep the full ring, fan-curve points and the temperature limit line draw their own ring, and effect tiles show the ring around the tile. (#718)
- Warning signs, pattern labels, the failed-file warning and the code editor's text are easier to read in the light theme, and red Delete and Discard words stay readable in the dark theme. Save and the other main buttons are always the same blue instead of taking the colour of the lights, so a red scene no longer makes Save look like a warning. (#726)
- Buttons, tick boxes, sliders and text fields have a clearer edge in both themes, and the layer being edited carries a blue bar down its side. (#727)
- The unsaved-changes prompt reads Save, Discard, Keep editing left to right, and the keyboard still opens on Keep editing. (#749)
- Displays: Stop now says it forgets the saved setup and asks before it does. (#737)
- Displays: an empty list says no display was found and offers "Check again". (#747)
- The busy note under the preview no longer talks about a "daemon". (#730)
- The banner while an effect is on the lights no longer shows a second Save. (#756)
- Discard in the unsaved-changes prompt stands apart from Save. (#757)
- The preview status is announced to screen readers. (#729)
- The code editor remembers whether you last showed or hid the code, at each window size. (#748)
- The pattern editor's LEDs can be painted from the keyboard: the arrow keys choose an LED and Space paints it. (#724)
- Gradient stop handles take an easier press without growing on the device. (#725)
- Holds and fades read as a number and its unit ("500 ms"), like the fields beside them. (#732)
- Opening a pattern shows a wait mark, so a slow open no longer looks like a hang. (#734)
- A failed save is reported once, in the editor's own row. (#735)
- A failed open now offers Try again. (#735)
- Undo and Redo name the change they take back ("Undo colour stroke"). (#737)
- A disabled Play preview now says why in the note row. (#738)
- Unsaved work is shown as a word beside the dot, not only as a small coloured dot. (#741)
- The pattern editor's keys keep their words on a phone. (#743)
- The new pattern's name field has a visible "Name" caption. (#744)
- An empty pattern library is shown as a first screen with a New pattern key, not as an error. (#747)
- Buttons and controls no longer show the web link hand cursor; only real links do, and a pressed button now steps its edge so the press reads in greyscale. (#749)
- The ARGB setup wizard's escape buttons ("Nothing lit up", "It never goes out" and the like) now carry a visible edge and face, so they read as buttons without hovering. (#746)
- A setting that cannot be changed now dims its value box, its picker and its label together, instead of looking live while doing nothing. (#738)
- The colour picker's hue strip is a full-height target now, so dragging the hue no longer slips into the colour square above. (#725)
- A stale effect preview dims like the rendering one, so a picture that stopped following your code no longer plays at full strength. (#741)
- At phone width, device and header names start at the left edge again, and the white-balance key keeps its word instead of becoming a bare glyph. (#715)
- The fans list keeps each header's mode word ("Curve", "Fixed", "BIOS") beside its dot at every width, instead of leaving three identical coloured dots. (#728)
- Peripheral sliders got a wider track to drag, and each layer's reorder grip is a proper target instead of a 20px strip. (#725)
- A resizable strip's LED range (for example "30 LEDs · 0–120") no longer clips behind the Balance button at 1440px. (#715)
- The window title now names the page you are on, such as "Scenes — canvas-rgb". (#749)
- The "not answering" page says canvas-rgb's background service stopped, with no address to decode. (#730)
- Status words say "background service" instead of naming a part of the app nobody sees. (#730)
- A device that is not connected now shows in the top status mark instead of "all connected". (#741)
- The page you open is sketched in place while the app first answers, instead of a blank window. (#734)
- When SignalRGB is running, the notice says to close it and offers Check again. (#735)
- Searching the command palette and finding nothing now repeats your search and offers Clear search. (#747)
- The Effects page's empty library now has an Import an effect button, not only a sentence about importing. (#747)
- A search or filter that matches nothing now says what is on and offers one key to clear it, and the title keeps the library's count. (#747)
- The effect count says "1 effect" instead of "1 effects". (#732)
- Deleting an effect asks with its name and says that its file is removed for good. (#732)
- Navigation rows now run to the left edge of the window, and at medium window widths every page name stays drawn under its icon instead of appearing only on hover (#743, #754)
- Effect settings now line up in one column of labels and controls, stacking cleanly on a phone, with the editor's title and captions at their intended sizes (#754, #755)
- Opening an effect to edit it now gives the editor the whole page instead of leaving a strip of unusable tiles and live filters beside it (#755)
- On a phone, attached device names wrap into view instead of scrolling sideways out of sight (#754)
- When saving a stack fails on a phone, the error and its Try again / Copy error keys stay reachable by scrolling, and the effect library at medium window widths shows all its tiles without sideways scrolling (#755)
- The tray icon now shows whether your lights are on, paused, or not being driven at all, and a fan problem has its own warning shape instead of a recoloured stripe. (#753)
- A greyed-out tray row or submenu now says why it cannot be used. (#753)
- "Check for updates" now shows that it is checking, and whether you are up to date or the server could not be reached, in the menu and the tooltip. (#753)
- The editor window now opens where you left it, at the size you left it, maximised if you maximised it, and comes back on screen if that monitor is gone. (#753)
- Starting canvas-rgb as administrator now says to close it and open it normally, instead of explaining the permission model. (#753)
- The LED strip preview no longer runs into the LED count beside it on narrow rows. (#715)
- The white balance key is called White balance, with a round colour dot and a chevron that says it opens a panel. (#715)
- The white balance panel says that a track saves as it moves, and its key is called Close. (#715)
- Dragging a white balance track changes the lights as it moves, not only when it is released. (#715)
- The white balance panel can put white on the lights while you compare, and takes it off when it closes. (#715)
- A light row has one direction control, "Runs the other way", instead of a second one inside the LED diagram. (#715)
- A light with one LED no longer shows LED-order and direction controls that do nothing. (#715)
- The direction switch and the shape keys move as soon as they are pressed, and go back if the change fails. (#739)
- Renaming a light finishes when you click elsewhere, not only on Enter. (#715)
- A device's detail line reads "DRAM · ENE" instead of adapter ids and an index. (#715)
- A device that drops off says what to check, and its return is marked "Back just now". (#741)
- "Why isn't my device here?" opens the checklist itself. (#748)
- The setup flow's last key is called Close. (#733)
- A stack is defined where it first appears: "A stack is a set of effect layers that play together." (#731).
- The taken-name notice starts with a capital: "Name exists" (#732).
- A failed stack save explains the problem in plain words instead of a file name and an OS error (#730).
- The stack preview has a Pause/Play key, and it honours reduced motion (#729).
- A stopped preview is drawn as an error and offers "Try the preview again" (#735).
- The Try key keeps a short visible label on narrow screens and says what it does when enabled (#743).
- The stack builder has one Save; the draft foot keeps Stop (#756).
- The stack builder's Undo key names the layer a delete removed ("Undo delete Heat") (#737).
- Escape abandons a stage drag or resize, a handle drag, or a rectangle being drawn (#724).
- When another window takes the preview, the builder says so and offers to take it back (#741).
- Revert in the stack builder can be undone with Ctrl+Z (#737).
- Layer rows can be renamed with the new rename button or F2, and moved with new up/down buttons; folding an inspector section now shows what it holds. (#724, #746)
- Deleting a layer no longer happens from a single Delete keypress on its row, and every deletion shows a "Layer X deleted" message with Undo. (#737)
- The area picker answers a drag or a device click in any mode, its rectangle can be moved and resized by its corners, and a rectangle can be set from the keyboard or the X/Y/width/height fields. (#742, #724)
- Out-of-range numbers typed beside a slider now say the valid range in visible text instead of a red border alone. (#745)
- The name-this-stack dialog states the allowed characters up front and keeps its field label visible while typing; the preset name box does the same. (#745, #732, #744)
- The choose-effect list now says when effects are loading, when none match, and when the list could not be read, with a Retry key. (#734)
- The library search shows its magnifier and names its scope ("Search effects" / "Search masks"). (#746)
- Delete in the layer inspector stands apart from Duplicate behind a divider, and the layer grip's keyboard hint prints the arrow keys. (#757, #732)
- On phones the mask chip's thumbnail and remove key keep separate touch bands. (#725)
- The Effects page says when a change to an effect's starting values is saving, saved, or failed, and offers a retry when it failed. (#740)
- Deleting an effect can be undone from the message (the file comes back; presets deleted with it do not), and its panel closes with it. A file that did not load asks before it is deleted. (#737, #735)
- Effect tiles and the effect's detail say "paused" instead of "running" while the lights are paused. (#741)
- The name of an effect tile starts with the effect's name, so voice control can say what is on screen. (#729)
- A file that did not load now offers Replace file and Delete file beside the reason. (#735)
- "Delete effect" and "Delete pattern" stand apart from the edit keys, in the danger look. (#757)
- A thumbnail that is still loading now says so, with a sweep and the word "Loading", instead of looking like a tile with no picture. (#716)
- The preset name field keeps a visible "Preset name" (or "New name") caption after you type, and the effects search keeps its "Search effects" caption. (#744)
- Deleting a preset no longer asks first; the eight-second Undo in the notification lane is the way back. (#737)
- The Play on key now says "Play on …" and the running count is its own line, so the action is never cut off. (#755)
- Clearing a ticked group in Play on now leaves the other groups ticked instead of narrowing to that one group. (#746)
- The New effect menu's "Code" choice is now "HTML effect", its chooser is "New HTML effect", and the empty copy panel no longer points at a button in another panel. (#731, #747)
- Play on's popover has a real heading and its Play key sits at the right edge of the dialog. (#729, #749)
- A refused number stays in its box, marked, so it can be fixed. (#745)
- A failed save says what failed and offers one retry. (#730, #756)
- The device-count line says "1 LED", not "1 LEDs". (#732)
- A configured header's direction switch keeps its label on a phone. (#715)
- The setup steps are marked by a check and a ring, not colour alone. (#715)
- An ARGB header with no saved size reads "Not set up" and "Size unknown". (#715)
- Looping effect previews in the code editor have a Pause preview key, so the picture can be stopped while you read or type. (#729)
- Effect names, pattern descriptions and device names wrap to two lines instead of being cut to fragments. (#755)
- A layer's mask chip puts space and a divider between its picture and the key that removes it. (#757)
- On a narrow window the Add mask key keeps a short visible "Mask" label instead of becoming a bare icon. (#743)
- Dialog keys read in the Windows order, main action first: Save then Cancel, Use this area then Cancel. (#749)
- The drag ghost's tag says Mask, with a capital M. (#732)
- Pattern editor: Cancel, Discard, Back and closing the window put a light's shape, first LED and direction back after an LED-order change, unless another window changed them meanwhile. (#740)
- Every control in the LED order picture is now at least 24 px across, so it can be hit with a mouse or a touch screen. (#715)
- A drag inside a group's device list now saves once, on release, and Escape calls it off. (#742)
- A device in a group that is not connected now says so on its own row. (#741)
- Deleting a scene or a group now says so and offers Undo. (#737)
- A refused change on the Scenes page now names the scene and says it was not saved. (#736)
- The scene menu's Delete is set apart and marked as destructive, and says why it is disabled for the last scene. (#757, #738)
- The Scenes page keeps its left edge on wide windows, wraps the scene keys on a phone, holds the brightness column steady, and keeps a short sharing-mode word. (#754, #743)
- The first screen waits for the list of lights before saying none were found, and says when that list itself could not be read (#734)
- The SignalRGB card says whether the app or its background service is running, and what to stop (#750)
- "Check again" on the SignalRGB card shows it is checking and says when SignalRGB is still running (#739)
- A failed rescan now says what to do next (#735)
- The help fold on the no-lights screen is named for what it holds (#748)
- The first-run panel keeps one height and Back sits at the upper-left on every step (#749)
- On narrow windows the first-run panel fills the window with a gutter instead of sitting in the lower-left corner (#754)
- The setup checklist waits while the header setup is open, and one "Later" defers both (#750)
- Pressing Escape while dragging a fan curve point now cancels the drag and puts the point back, instead of writing the dragged value to the fan. (#724)
- A removed or moved fan curve point can be undone from a button beside "Add point". (#737)
- A fan reading 0 RPM under a curve or fixed duty is now marked "Stopped", and the panel says what the mode asks for beside what the header is at. (#741)
- The empty Temperatures panel now says no temperatures are being read and links to Help. (#747)

## [0.21.3] - 2026-12-13

### Fixed

- Daemon: a first-run setup whose sized ARGB headers and first-run scene cannot be saved is no longer marked done, and the headers are resized only after that save lands, so a failed save leaves the store, the files and the lights agreeing and the next start sizes the headers again, instead of a header that stays dark after the restart with no message. A header the device reports as not resizable is left out of the sizing, and a header already at its saved size is not resized again. (#692)
- Daemon: a chain commit now writes its setup's restore record and its intent as one set, so a failed write leaves the record the setup wrote and no new intent, instead of a new intent beside a record the set could not replace. (#681)
- Daemon: deleting a light, deleting a saved pattern or stack with its presets and favourite, and recovering the files of an interrupted chain setup now write every file they change as one set, so a failed write leaves the previous files in place instead of a scene, preset or favourite that names something that is gone. (#681)
- Daemon: first-run setup now saves the sized ARGB headers and the first-run scene that lights them together, so a failed save leaves the saved zone sizes and scenes exactly as they were instead of zone sizes that disagree with the scenes. (#681)
- Peripherals: saving Read or Change is limited to a 256-byte device id and 128 saved devices, so a script with the API token can no longer grow `peripherals.json` until the daemon cannot read it and every saved mouse and controller permission is ignored; a file that already holds more entries or a longer id still loads, and each of its devices can still be changed and switched off. (#684)
- Daemon: two config imports in the same second now keep separate pre-import snapshots; the second no longer reuses or deletes the first, so both recoveries stay available. (#632)
- Daemon: a config import now writes its config, scenes, lights, effects, zones, displays, stacks, patterns and fan copy as one set, so an import that fails leaves the machine as it was instead of half applied. It refuses before changing anything when a file it writes cannot be snapshotted, with a conflict that names the file; a file it does not write, such as a locked or oversized `layouts.json` or `peripherals.json`, is skipped in the snapshot, recorded, and left alone. (#632)
- Daemon: when one save writes several files, a reported failure now leaves every file as it was instead of a mix of the old and new save that no version of the app ever made. This covers the save-all set (config, zones, effects, displays and peripherals together), a chain commit's scenes, lights and zones, the first run's lights and scenes, and the cleanup of a leftover light. A crash or power loss in the middle of a save can still leave a mix. (#632)
- Daemon: first-run setup reads at most 8 MiB of the newest SignalRGB log, so a log grown to a gigabyte no longer stalls setup or fills the daemon's memory; an over-cap log is skipped, the log line names its size, and the JARGB header counts stay unknown until the guided step. (#676)
- Daemon: every request now has a time limit and there is a limit on how many run at once, so a stuck window or a stalled request can no longer pile up until the editor shows "Daemon connecting" although the app still runs. A request that outlives its bound is answered with a clear error and the daemon frees its work, and when the daemon is at its limit it answers at once with a busy error instead of queueing. The slow jobs by design (the diagnostics bundle, the config import, an effect import, the thumbnails and the update install) keep the time their work needs. (#636)
- Daemon: a program that opens a connection to the API and never sends its request, or stops halfway through it, no longer holds the connection for ever; the daemon closes it after 10 seconds, and a connection that sends nothing at all is closed the same way, so stuck clients can no longer pile up until the app cannot answer. An idle connection is closed at that bound too and the next request opens a new one. (#636)
- Effects: a hue's default or a number's step that is not a finite number (`NaN`, infinity) is now reported and the property is left out, so the editor no longer gets a control that does nothing; a step of zero or below keeps the property with the default step of 1 and a warning that names it. (#668)
- Effects: an effect file dropped straight into the effects folder is read only after its size is checked, so a file grown to a gigabyte no longer stalls the daemon or the editor's effect list; it is listed as a file that did not load, with its size and the 8 MiB limit, and never plays, while an import stays limited to 1 MiB. (#656)
- Effects: a new effect whose file name is longer than the file system can hold is refused with a 422 that says the name is too long (the limit is 219 characters) instead of an internal error; effects already in the folder with longer names still list, open and delete, and a full path over Windows' path limit is refused the same way. (#652)
- Effects: an effect file made of many tags is now scanned in one pass, so a large file no longer stalls the import or the app's start-up scan. (#667)
- Tray and service: a saved file that exists but cannot be read (another program holds it, its permissions changed, a disk error) is kept and left alone for the run, so the tray keeps the editor and update channel you chose, a pending update and the onboarding count, and the service keeps its safe-start streak and mode. A damaged file, which reads but does not parse, is copied beside itself as `*.corrupt` before defaults are used, so its bytes are never lost and the feature works again. (#638)
- Daemon: a saved config, scenes or other data file over 8 MiB is refused before it is read: the daemon starts from defaults, leaves the file where it is, and refuses to write over it, so a file grown by a bug or a script can no longer stall the daemon at start or fill its memory. (#635)
- Diagnostics: saving or listing the diagnostics bundle no longer slows the rest of the app while a large log is read and zipped. (#631)
- Fans: a program on your PC that connects to the fan service and then sends nothing, or half a message, no longer holds the connection open forever. It is closed after a few seconds, and the number of connections served at once is capped, so idle connections can no longer use up every slot and make the app and tray report the service as down. (#629)
- Stack preview: a stack preview in a window that stopped responding no longer blocks the next one; the daemon drops the stalled preview socket after the send timeout so a new window can preview. (#630)
- Daemon: a settings file that exists but could not be read is no longer treated as missing, so the next save cannot replace it with defaults; the file is left alone and the save refuses, naming it, until the daemon restarts. The API token is the one exception: it is a random secret with no user data, so a new one is made instead of leaving the lights dark. (#626)
- Service: a `fans.toml` or `chip.toml` that will not parse is copied beside itself as `*.corrupt` before the service starts from defaults, so the next fan save no longer destroys the profiles, curves, hot limits or header overrides it could not read. If the copy cannot be made, the service leaves the file alone for the rest of the run. (#627)
- Fans and settings: when the fan service takes the pipe connection and stops answering, the Fans page keeps updating and those routes answer within seconds instead of waiting for the rest of the run; the daemon closes the stalled connection and reconnects. (#628)
- Editor: right-clicking no longer shows the browser's menu, links and images cannot be dragged out, F5, Ctrl+R, Ctrl+F, Ctrl+P and the other browser keys do nothing, and the nav, bars and buttons no longer take a text selection while text fields and copyable values still do. (#641)
- Editor: links outside the app open in your browser instead of replacing the editor, "Open link in new window" no longer opens a bare WebView2 window, Ctrl+wheel no longer zooms the window, and release builds keep devtools off. (#641)
- Editor: the browser's own keys (F5, Ctrl+R, Ctrl+P, Ctrl+F and the rest) are now switched off at the editor's webview as well as in the page, in release builds, as a second layer under the page's own guard. (#697)
- Service: the PawnIO runtime DLL is loaded with its dependencies searched only in its own folder and System32, so the SYSTEM fan service can no longer load a DLL planted on a user-writable PATH folder through a dependency. (#659)
- 8BitDo Ultimate 2: the controller's XInput library is loaded from System32 only, where Windows ships it, and no longer through the DLL search path. (#659)

## [0.21.2] - 2026-12-12

### Removed

- Tray: the experimental GPUI editor is gone; the tray always opens the editor window. (#203)

### Fixed

- Page bar: on a phone a page with its own keys (Save, Apply, New effect, Undo) always holds two rows — the title above, the keys below — so the bar is one height and the page below it never jumps; each page gives up its context, its now-playing detail, its status words, its keys, its switch, its power words and finally its primary's label in that order, and the strip's thresholds are the widths its own rows were measured at. (#586)
- Devices: the white-balance hint ("Show White on every light…") wraps instead of ending in an ellipsis, so the instruction is read whole. (#586)
- Fans: a fan profile saved from a window that never saved it before is now checked too, so another window's newer save of it is refused with "changed in another window" instead of being overwritten. (#473)
- Phone pages: the page bar (Save, Apply, Revert) stays under the top while the page scrolls, so a change made far down a page can still be saved. (#591)
- Credits: the page scrolls on a desktop window instead of cutting off everything below the first panel. (#596)
- Help & About: the Restart in safe start and Release notes keys no longer touch. (#596)
- Devices: in a wide, short window a long device name or sub-line grows its row instead of drawing over the row below, and an ARGB header's state ("8 LEDs · shown 8 times") wraps instead of running under its Set up key. (#597)
- Stacks, patterns, fan profiles and settings: a save from a window that is out of date is refused with "changed in another window" instead of overwriting the newer one. (#473)
- Updates: What's new now lists every release between the version you came from and the one running, newest first, each under its own version and date, so an update that skipped releases shows all of them. (#595)
- Devices: a failed HID call on the ROYUAN keyboard or the CHIONE display is reported as a link failure (`Io`) instead of a protocol error, so the log and the error a caller reads say the device stopped answering rather than that it refused the request, and a device that is gone is handled as gone. (#570)
- Site: after the page stalls, the hero glow catches up at its normal speed instead of jumping, and a burst of catch-up frames no longer moves it several frames' worth in a few milliseconds. (#611)
- Editor: saving a stack, a pattern, a fan profile or the settings from a window that read an older revision now says "Changed in another window" and takes the newer document instead of overwriting it, and the settings this window's own pause, brightness or warmth changed are re-read so that same window's next save is not refused. (Refs #473)

## [0.21.1] - 2026-11-28

### Fixed

- Editor: on a phone, Scenes and Displays fit the window instead of scrolling the whole page; the scene's rows and the display cards scroll in their own list. (#593)

## [0.21.0] - 2026-11-28

### Added

- First run now leads to a setup checklist on Scenes that ticks itself off, can be hidden at any time and reopened from Help, and "See it without hardware" shows the editor on sample data without touching your PC. (#579)
- Errors: every error body is scrubbed at the API edge, so a profile path never reaches the editor, and each error carries the next step. Inline errors share one anatomy with a key row; the daemon-down and engine-down pages and the fan-service banner offer Try again, logs, diagnostics, a pre-filled report and Copy details. (#576)
- Diagnostics: Save diagnostics lists the files before saving, then gives the zip's path, the number of names replaced and a Reveal in Explorer key. The zip scrubs every text file, replaces each device id and USB location with one stable alias across all files and logs, and includes service logs only when the folder passes the fail-closed check. The tray can save it with the daemon down. (#575)
- Report issue: Help & About and the recovery pages preview one pre-filled issue address built from the scrubbed report; the address opens only on click and stays under 6000 encoded characters, dropping hardware first and copying the full text when it has to cut. (#575)
- Hardware notes: when OpenRGB is down or the fan chip cannot be reached, Devices, Fans and the status strip say what is affected, why, how to fix it and when to ignore it. The page notes can be dismissed; they come back when the problem clears and returns. Help & About gains a "Why isn't my device here?" checklist. (#580)
- Editor: a Credits page at /credits/ credits the people and projects canvas-rgb builds on and lists the third-party licences behind Rust and npm packages, grouped by licence with the full texts behind one disclosure each. It is linked from Settings > Version. (#578)
- Help & About: a new page with the app's version, build, Windows edition and service version, a scrubbed copy of the support report, and links to the docs, source, release notes, privacy and credits. (#574)
- Docs: `docs/privacy.md` lists, in plain words and with file-by-file evidence, the app's network requests — the daily update check (including a probe of a failed feed), the optional experimental feed, the signed installer, the OpenRGB download during setup and a shipped setup helper that downloads only when run by hand — and everything that stays local. The site is out of scope. (#581)
- Safe start: after a run that crashed, the app starts with fans on BIOS control, user effects and the saved scene off, and every light on (at least 20% bright) playing the built-in Breathing effect. A banner, the status strip, the tray, `canvas-rgb status` and Help & About show the state and offer Start normally. (#577)

### Changed

- Editor: the page bar, the status strip and the rail now follow one priority order measured from their own width. A page's title never shrinks, the profile switch becomes a dropdown and secondary keys move to the overflow when space is short, the rail shows a value whole or not at all, pages with actions get a fixed two-row bar on a phone, and the audio-source value wraps instead of being cut. The name of what is playing is shown once, moving to the keys' line or into the page when the title's line cannot hold it. (#586)

### Fixed

- Preview: Help & About now says the app's identity and system report are available in the tray app only, instead of showing a failed read on sample data. (#579)
- Setup checklist: "Lights found" no longer ticks from a device count the light engine left behind when it stopped answering. (#579)
- Credits: expanded licence texts reflow into paragraphs that wrap at any window width, keeping notice numbers, headings and copyright lines on their own lines. (#584)
- Credits: the installer now ships the page's third-party notices, each notice carries its copyright holder, and credited links open in your browser instead of the editor window. (#578)
- Help & About: the report now scrubs the real 8.3 short name of the profile and only whole user or machine names, free-text device names cannot add rows or cells to the report, a disconnected service is no longer shown as connected, "Last run" reads in plain words, and the page's links and receipt no longer overlap or move as they load. Go-to addresses stay on one line with the full URL on hover, and release notes are linked once, in the identity panel. (#583)

## [0.20.0] - 2026-11-26

### Added

- Peripherals: the 8BitDo Ultimate 2 is recognised over Bluetooth. The Peripherals view names it "(Bluetooth)" and shows its battery while its reads are on. Its profiles, button map and stick ranges can be changed only through the 2.4G receiver or a USB cable, and the read's message now says that in plain words. (#566)

### Fixed

- Peripherals: a controller on Bluetooth, or in DInput mode on the 2.4G receiver, says once and in plain words why its settings cannot be read there and what to do. Change and Read again are switched off on that connection, and the page no longer promises to read the settings later. A refused change now names the setting by its label instead of its internal key, the write guards name the device and the Change or Read switch, and device failures give a whole sentence with what to do; the keys, ids and protocol bytes go to the log. A change that did not finish says so on the page: it may be only partly on the pad or mouse, and Read again shows what it holds, instead of saying the device stopped answering. A pad that moves to another connection while the page is open is picked up by the list's refresh: the earlier sections go and Change is shown switched off until the new answer lands. A mouse that has not been read no longer says it is read while you are away. (#572)

## [0.19.0] - 2026-11-26

### Added

- Docs: the website has developer documentation at /docs: a getting-started guide for the local API (the token, the guards and how to check the listener before sending it), a page for each of the 66 API routes with its request, answer, fields and a tested example, a page for each CLI command with its flags and exit codes, and a guide to writing effects. Agents can read every page as Markdown, with `llms.txt` and `llms-full.txt` at the site root. `canvas-rgb scenes set --help` now says it takes a scene's name or id. (#540)
- Devices: the 8BitDo Ultimate 2's two stick rings can join the lighting engine as one device of two rings of 12 LEDs that takes one still colour set per scene. A scene change writes that set to the pad's stored profile only while you are away from the keyboard and mouse, only when the pad's reads and writes are on, at most once in 10 seconds, 4 an hour and 24 a day, and the profile is read back and restored if it does not match. The two rings are named Left stick and Right stick and start as rings drawn from the top, clockwise; their colour and LED order were checked on the pad with `ring_s3`. `ring_probe` (a canvas-adapters example) reads the pad's stored profile, writing nothing, and `ring_s3` writes pure red, or one marker colour per LED, to the rings once and puts the saved profile back. (#376)
### Changed

- Patterns: the editor's controls are tidied. Every word in the frame strip is 14 px or more, the Loop key sits beside Add and Play so it is always on screen, and the frame strip is two rows at every width. "Find LED 1" and "Reverse" are worded keys at the top of the device instead of two bare corner icons, and the notch has room above it. The device's well has the same corner as the strip, the title lines up with the other pages at 1920 px, a connector's panel labels its Cut or Fade row, and on a phone the header is two rows instead of four, the tools take two rows instead of three, the Spin speed one instead of two, and the page no longer scrolls at 390 px. (#468)
### Fixed

- Peripherals: the Attack Shark X6 is no longer read in the background while you are away. Waking the mouse during that read could knock it off its receiver until the receiver was plugged in again. The mouse is now read only when you press Read again. (#567)
- Peripherals: after the Attack Shark X6's receiver is plugged in again, the mouse can be read again: the first read meets the old connection, fails once and closes it, and the read after it finds the receiver. Before, every read failed with "the device is not connected" until the daemon restarted. (#568)
- Installer: the developer setup starts the tray when it finishes, instead of leaving it closed until the next sign-in. (#555)
- Installer: a silent update installed by hand brings the tray back afterwards. (#552)
- Editor: with `CANVAS_RGB_HOME` set, the editor reads the API token from that folder, the same one the daemon writes it to, instead of the default folder (where it got 401s). (#543)
- Security: the tray uses `cookie` 0.18.3, the release that fixes RUSTSEC-2026-0594 (private cookie nonces can repeat after a fork; Windows applications are not affected, so this clears the advisory gate). (#557)
- Security: the tray uses `url` 2.5.9, the release that fixes RUSTSEC-2026-0592 (a stack overflow on nested `blob:` URLs). (#545)
- Security: the daemon locks the API token file down to the logged-on user and SYSTEM on every start, not only when it first creates it. A token file that was copied in, restored from a backup or made by an older build keeps its token and gets its permissions put right; when they cannot be put right the daemon refuses to start and names the file. The installer puts the same permissions back on a token file it finds. (#542)
- Patterns: adding, copying, deleting or moving a frame no longer loses the transition you set for the loop (the last frame back to frame 1); the loop connector stays on whichever frame is last, and a frame that stops being last passes to the next as a cut. (#468)
- Light setup: the orange-light question now asks for the whole case ("in total, adding up every fan and strip") and shows both answers as pictures (one orange light in all means a row; one on every device means a shared signal), and the "Eight 1-LED devices" warning names what it means (every device shows the same colours, one per LED) and what to do, so a header whose fans and strip share one signal is easier to answer correctly. (#470)

## [0.18.1] - 2026-11-21

### Fixed

- Devices: a USB light that drops off and comes back, like the HyperX QuadCast mic, lights up again instead of staying dark until canvas-rgb reconnects to OpenRGB or you rescan. (#534)

## [0.18.0] - 2026-11-18

### Added

- Patterns: pick the shape a light is in (Line, Ring, or Grid where it is one) on its Devices row or in the pattern editor, paint a Gradient round the ring with Wrap so the end meets the start, and turn on Spin to make the pattern turn along its LEDs at the same speed on any fan; colours blend in OKLab, so red to blue passes through purple. (#468)
- Patterns: a pattern can have several frames that play in order on the lights. Each frame holds for as long as you set, and the connector between two frames is a Cut or a Fade (how long it takes and its pace, in perceptual colour); the last connector loops back to frame 1 or stops. The frame strip adds, copies, deletes and reorders frames (by keys or by dragging), undo covers all of it, an fps control sets every frame's hold at once, and Play previews the pattern in the editor with the same maths the lights use. A pattern with one frame plays as before, and so do older patterns whose frames hold 0; a hand-made patterns file whose frames hold more than 0 and name no transition now cuts between those frames. (#468)
- Patterns: a light's ring or line view now marks which physical LED is LED 1 and which way the run goes. Drag the notch or use the arrow keys (Home resets) to move LED 1, and the real light flashes that LED while you set it; patterns and canvas effects both start their run from the LED you choose, and a reversed light keeps that LED first and runs back from it. The flash lights the right LED on a part of a header, and a drag in the small Devices view lands on the LED under the pointer and saves once when you let go. (#468)
- Patterns: a group that plays a pattern can run it through its lights as one sequence. A shape picker in the group's sheet chooses Each light (every light plays the whole pattern, as before), One ring (the lights' LEDs joined end to end in the order of the group's device list, the last LED of the last light meeting the first of the first) or One line (the same run with two ends). The pattern is fitted once to all those LEDs, Spin carries a colour across each join from one light to the next, each light still applies its own first LED and direction, and each device's fit note (Fits, Stretched, ...) describes the whole run. Reordering the devices reorders the run, and a change of the picker reaches the lights at once. A canvas effect ignores the picker. Checked on fake devices only; a real-hardware check is still to do. (#468)
- Devices: the ROYUAN MonsGeek keyboard has live per-key frames, off by default and turned on with the `CANVAS_RGB_ROYUAN_LIVE=1` environment variable. The key map is still being mapped, so which key lights for which cell is not settled. (#10)
- Scenes: the command line's groups file can name each group's shape (`"sequence": "ring"`, `"line"` or `"each"`), so a scene can be made as One ring or One line in one request, and a renamed group keeps the shape the file names. (#504)

### Changed

- Devices is laid out like the other pages now: every list sits on a surface, an ARGB header is one row with its state, the device's real connection state and a secondary Set up key inline instead of a second row, and each light's name, shape and direction line up in the same columns; a one-LED light shows no shape switch and a grid shows its grid shape. (#471)

### Fixed

- The daemon, service and HTML tests no longer fail by chance on a busy machine: chain setup, device rescan, resize, effect-import and boot-color tests wait for the fake OpenRGB server's own events instead of a five-second reply clock, and the paint-effect loop tests no longer judge loop closure against a shared runner's 100 ms frame budget. (#519)
- Patterns: when you save a pattern with fewer frames, a group that had gone dark because the scene's frame budget was full now comes back on as soon as it fits, without reloading the scene. (#518)
- The editor keeps answering while the daemon saves a setting or a scene: a slow disk no longer makes the API appear dead while the port stays open, two saves made at once (two presets, say) both land, and a save the editor abandons halfway still finishes or is undone, including deleting a pattern or a stack together with its favourite or presets. (#241)
- Logging: if the file for today's log is replaced by a link or junction, the daemon now names the path and refuses the write instead of following it; both the rolling log writer and the crash writer check, and a link or junction at the log folder or its parent now stops the daemon's logging from starting, before it prunes anything. (#72)
- Devices: on an older OpenRGB (protocol 5) a Rescan can no longer send a colour, an identify or a zone resize to the wrong device, or read another device's colours back (`canvas-rgb diag readback`). OpenRGB swaps its device list in before it tells canvas-rgb, and an older OpenRGB names each device by its place in that list, so a packet sent in between landed on whichever device now sat there; canvas-rgb now holds every such packet from the moment it asks for the rescan until OpenRGB's list settles (the lights stay dark a moment longer). A Rescan started while OpenRGB's list was still changing no longer pegs a CPU core for up to 15 s and answers "still detecting"; it now ends at once with "OpenRGB did not start detection" and reads the list again. OpenRGB 1.1 and newer names devices by id and is unchanged. (#509)
- Devices: on an older OpenRGB (protocol 5), a refresh that arrives while a Rescan waits no longer reads OpenRGB's device list before it has settled when canvas-rgb holds no devices yet; it answers with no devices until the Rescan ends, as it already did with a list in hand. (#520)
- Patterns: painting a frame of a pattern with several frames now puts only that frame on your lights, standing still, instead of playing every frame while you paint; Play sends the whole timeline, and Stop puts the frame back. The preview now starts on the same moment as the lights, so the dots and the lights are in step to within a round trip and an engine frame (about 34 ms on the test lights), and the daemon no longer starts a running pattern draft over from its first frame on every five-second heartbeat, on selecting a frame while it plays, or on a stroke that changes only colours; a spinning ring carries on from its angle while you paint it, and starts over only when its speed, timing or frames change. (#481)
- Patterns: a pattern of many frames now fits each frame once for all the lights of one size, so ten identical lights hold the memory of one. A scene keeps at most 4,000,000 fitted LED-frames across its patterns (30 lights of 300 LEDs and 256 frames is 2.3 million); a group past that is dark, however the pattern got there (a scene, a scene save, a pattern save or a pattern draft), and its row names the pattern's frames, what they cost and the limit, so you can give the pattern fewer frames or play it on fewer lights. The editor does not show that sentence before you save. (#481)
- Fans: the editor now draws a GPU fan header's floor line at the daemon's 30% minimum instead of 20%; a bulk Fixed duty under 30% is raised to 30% before it is sent, as the service requires. (#507)
- Patterns: with two lights of the same size the header's shape picker asks which one to change instead of silently picking the first, and offers only lights already in the pattern's shape (every light of the size only when none is, since the shape change is what brings one into step); picking the Gradient tool on a painted pattern keeps its colours until a stop is edited (with more than 8 LEDs the sampled stops replace the painting on that first edit); each arrow nudge of a stop is undoable; one drag of the spin slider, one held arrow key and one Spin/Off click are each one undo step, so none of them can push paint strokes out of the undo history (a key held while the focus leaves, or while another key is tapped or a drag ends, still counts once), and two quick Undo presses undo two steps; undoing or redoing a shape change writes the light's arrangement back or forward with the pattern's shape, puts the light back to the shape the pattern kept if another edit lands while the write is in flight, restores the gradient's Wrap with the shape, and leaves a light changed in Devices alone with the reason in the note row; a light the daemon will not change leaves the pattern's shape and the history where they were; closing the editor while an undo or shape write is in flight no longer puts the pattern back on the lights; a Spin at 0 turns/s reads as Off; unequal frame holds read as "mixed" instead of a made-up fps; and a frame connector's popover opens inside the editor rather than over the sidebar. (#481)
- Scenes: editing a scene from the command line no longer turns a group's One ring or One line back into Each light. A group keeps the shape it had; a group with a new name starts at Each light. (#504)
- Scenes: a group's fit note and the effect picker's mark now count the run the way the daemon plays it. A light whose device is listed but unplugged keeps its LEDs in a One ring or One line run instead of making the editor's run shorter, and a zone that reports more than 4096 LEDs counts as 4096, so the editor no longer says Fits where the lights are Stretched. (#504)
- Devices: the editor now applies the same drive rule as the daemon to device ids with non-ASCII letters, so it no longer offers Remove on a light whose device the daemon drives (the daemon would refuse it). (#501)
- Effects: after you leave the stack builder or the pattern editor's own page with unsaved changes (Cancel, a rail link, the browser's Back, Save or Discard), one Back now goes to the page before the editor when the app opened it from another page, and a rail link no longer leaves a fresh editor to go Back to. A copy of the builder stays ahead of you in the history, but a Forward onto it opens the effects page, not the builder. A link into the pattern editor from a page that holds unsaved changes now opens the editor. Checked in Chromium; a browser without the Navigation API still goes to the effects page on Back. (#484)
- Scenes: a named "not connected" light left in an older lights.json on a device the app does not drive can now be removed from the add-devices list. The daemon takes a snapshot first, takes the light out of every group (dropping a group it leaves empty), and the editor says which groups went. (#414)
- Scenes: removing a leftover light can no longer race a scene save and silently put the light back — the delete takes the scene order before it writes and moves the saved scene's revision, so a save from before the removal is refused instead of overwriting it; the editor no longer offers Remove for a light the daemon drives that is merely unplugged. (#414)
- Deleting an effect no longer drops a preview that is live on the lights: the scene that goes on after a delete now waits for a preview that landed while it ran, so the editor's preview stays on the lights until it is ended. (#500)
- Devices: Rescan now asks OpenRGB to detect hardware again, and ends on OpenRGB's own "detection finished" signal (OpenRGB 1.1 and newer, the version canvas-rgb ships). While a detection runs, however long it takes, the daemon keeps its device list; the new list, shorter or longer, applies once when the detection ends, and a rescan answers with the list held when the detection is still running after 15 s. If every OpenRGB device is unplugged, the empty list applies when the detection ends. When OpenRGB restarts and the daemon reconnects, the devices it had stay: a list that adds devices applies at once, and one that drops a device applies after OpenRGB says its detection finished, after a rescan you pressed, or when the same list has been read for 30 s with no detection heard (an unplug can show up to 30 s late); an empty list applies only after the detection finished or a rescan. A rescan pressed during a detection waits for its end instead of saying detection did not start. With an older OpenRGB (protocol 5), which sends no detection signals, the lights pause during a detection, a list that adds devices applies once it has stopped changing for 2 s, a list that drops a device applies after a rescan you pressed or after 30 s of the same list, and an empty list is never applied by waiting. Checked against a fake OpenRGB only; a real-hardware check is still to do. (#290)
- Patterns: the pattern editor asks before it throws unsaved strokes away, on the Cancel key, on a rail link, on the phone sheet's Back key, on the browser's Back and (in a browser) when the page closes, both in the effects view and on its own page: Save keeps the strokes, Discard drops them, Keep editing stays; after Discard or Save, one Back goes to the page you came from (to the effects page when the browser cannot say there was one), and a Forward onto the editor's old history entries opens the effects page instead of an editor. (#474)
- Light setup now offers an ARGB header that has a size but was never set up (once, and "Later" is remembered), so the devices on it get checked instead of the header being skipped; on Devices such a header reads "Not checked" instead of "Not set up". (#470)
- The icon rail's hover label stays invisible until it has been placed beside its icon, so it can never show at the window's corner. (#478)
- Scenes: a group's list of effects and presets no longer runs through its picture band and the flow across / each its own switch. The band is the sheet's own header and the list scrolls in a pane under it, so no row is ever drawn in the band's pixels or cut by its edge, and a group's own effect picker no longer covers its mode switch when the window is short or narrow. On a narrow window a group row's mode switch now sits after the brightness fader, on the same line. (#469)
- The editor's left rail no longer scrolls sideways: its tooltips reach over the page without adding a horizontal scrollbar, and the rail still scrolls up and down in a short window. (#467)
- The status and scenes pages keep answering while the render engine is slow: the daemon keeps the engine's numbers fresh and reads them, it says the engine is not answering when it is not, and a scene change that landed is not reported as failed. The editor tells a daemon that is up from one that is gone. (#241)
- Effects: the New effect menu's Stack, Pattern and Code keys show their name and full note inside the key, with the icon centred and no text crossing the border. (#466)
- Resizing a zone keeps the lights working when you close the tab while it works: the OpenRGB link no longer breaks and pauses every light for a reconnect, the new LED count lands right away, and a device that is behind shows the newest frame instead of an older one. (#308)
- Setting up a header keeps the lights working when you close the window while it works: the OpenRGB link no longer breaks and pauses every light for a reconnect, and the setup finishes as a whole instead of being left half done. (#457)
- Tray tests: the update suite no longer reads its verdict off the machine's clock, so a busy runner can no longer fail or hang it. (#242)
- Devices rows and Peripherals switches stay inside desktop windows from 721px up: the device list scrolls in its pane and the mouse's Access switches wrap to their own line when they stop fitting. (#89)
- Effects: a same-length edit to an effect file saved inside one clock tick is now picked up on the next rescan (#75)
- Importing an effect whose script does not finish loading within 10 s is refused and nothing is saved, instead of saving it and retrying the same load every few minutes; an effect the machine was only too busy to load at the usual two seconds is saved and retried as before (#75)
- `effects check` reports a load that ran out of time in plain words instead of the runtime's raw `timeout:` text (#75)
- The "frame write failed" warning keeps its daemon log target, so a `RUST_LOG=canvas_rgbd=...` filter still catches it. (#87)
- Every daemon log line that moved out of the daemon's own program keeps its daemon log target, so a `RUST_LOG=canvas_rgbd=...` filter catches all of them. (#446)
- Scenes: a light strip playing a stack that mixes Fire or Audio Spectrum with another effect now shows every layer its own way, including layers kept to one device, zone or rectangle and layers shaped by a mask effect. (#427)
- Scenes: on a strip playing a mixed stack, a layer whose own mask only partly covers it or fades across a light now reads as it does on the stage, and a slow layer that has faulted keeps lighting the strip with its last picture, as it does on the stage. (#427)
- The site's hero glow no longer shows a faint line where it crosses the section edge, and a long sweep takes the same time at 30, 60 and 144 Hz. (#63)
- Effects: a library tile whose render runs out of time now gives a plain reason, and the time spent loading a slow effect counts toward the render budget instead of being added on top of it. (#58)
- Installer notes: a failed start of canvas-rgb after an update is now named in the final note with what to do, and an uninstall that found no installation no longer claims it could not stop the service. (#77)

### Security

- The editor's framework, Next.js, is on 16.4.6, which fixes GHSA-mfr8-8qww-v76h (information disclosure across root params when a `use cache` function runs through `unstable_cache()`). The editor is a static export and uses neither feature, so the fix removes a build-time security warning and changes nothing you can see. (#463)

## [0.17.0] - 2026-11-16

### Added

- Peripherals: the controller drawing lights the buttons you press, and shows the trigger travel and where the sticks stand (#375)
- The command line can put the scenes in a new order (`canvas-rgb scenes order`) and move or copy a group to another scene (`canvas-rgb scenes group move`), with a dry run that saves nothing. (#368, #371)
- Scenes: the open group shows the picture its own effect draws, so you can tune it while you watch (#378)
- Scenes: the groups inside a scene can be put in another order: drag a group's handle, use the arrow keys on it, or pick Move up / Move down in the group's menu. A group's colour now comes from the group itself, so it keeps its colour when it moves; a scene made before this may show a different colour once. (#384)
- Scenes: a group can be moved to another scene, or copied into it, from the group's own menu; each scene says what lands there and what leaves before you commit. (#368)
- Scenes: the scene keys can be put in another order: drag one, use the arrow keys on it, or use the scene's own menu. (#371)
- The command line can list your lights, create, edit and delete a scene from a file, and import, check, read and delete effects and save and delete presets, with a dry run that saves nothing; a run can only delete what it made. A new agent skill, `canvas-rgb-scene`, uses these commands to build a scene for you and leaves your lights on the scene they had. (#377)

### Changed

- A scene can have two groups playing HTML effects (#370)
- What's new shows each release as sections grouped by area, with a link to each issue (#365)
- Setting up an ARGB header starts with a short introduction, counts the orange lights you can see first, and names every step in plain words; a header you cannot see into has a way out. (#381)

### Fixed

- Setting up a chain keeps the setup open while your device answers a save slowly, so a slow reply no longer loses the header's earlier length. (#429)
- Scenes: putting the groups in a new order no longer restarts their effects, so the lights stay as they are. The order is for display only. (#384)
- The header setup no longer opens by itself once you say Later, close it or press Escape (#380)
- Peripherals: the device tabs are set in the same font as the tabs on the other pages. (#373)
- Peripherals: the DPI stages sit in even columns at every window size, so the mouse's settings no longer reshuffle the panels beside them. (#373)
- Peripherals: a device with a long name keeps its row in the page, cutting the name with an ellipsis. (#373)
- Peripherals: the "Read again" tooltip says what a read really does, and nothing claims the mouse pauses for seconds. (#374)
- Peripherals: the tooltip promises the stutter only for the mouse, the one device whose read has been watched. (#374)
- Every message looks the same, and the update notice no longer repeats the version (#366)
- Scenes: the effect picker keeps one width when you point at a row, and the tag that says what the group plays no longer moves the menu. (#367)
- Colour picker: the colour swatch and its preview no longer pulse while you drag a colour. (#369)
- The sidebar strip shows your lights' real colours in a scene (#379)
- Effects: adding a second starter stack while the first is still loading keeps both stacks' layers. (#332)
- Rain: Trail Length now changes how long each streak is (#383)
- A header whose devices all show the same lights (a splitter, a hub) is saved as one light shown several times, no longer as many one-LED fans. (#382)
- Effects with thin moving lines, like Rain, now animate on strips and fans. (#372)
- A leftover entry for a keyboard the app drives itself no longer shows up in Devices as a nameless, not connected light. (#393)
- Fire and Audio Spectrum fill a strip again, flame height and bar height included. (#400)
- Fire and Audio Spectrum inside a stack fill a strip too, when every layer of the stack reads the full height (Fire, Audio Spectrum). A stack that mixes them with another effect still shows its top layer's middle cell on a strip. (#407)
- The boot colour and the black paint no longer write to OpenRGB's copy of a keyboard the app drives itself. (#413)
- A brightness or props change beside a scene with more HTML effects than the limit allows no longer starts the extra effect. (#419)
- The text on a primary key stays readable as the lights change colour: every hue of both themes keeps 4.5:1 on the key, where yellow in the light theme dropped to 2.2:1. (#423)
- Scenes: the scene's name reads in full in the phone header; the state mark keeps its icon, and its tooltip and details panel name the fault in words. (#422)

## [0.16.0] - 2026-11-15

### Added

- Chains: tell the app what is on a header in three steps: drag, type a number, confirm. (#338)
- Chains: setup comes to you on first run, and Devices can redo any header. (#338)
- Scenes: several effects at once, one per group of devices. Switching scenes fades from what each strip shows, black included after a pause (#310)
- Effects: Play on chooses the groups; the builder shows the group you are tuning. (#310)
- The app opens on Scenes: your groups, their live lights and what each one plays. (#310)
- Scenes: tune an effect inside its group, and make groups and scenes from your own devices. (#310)
- Command line: `canvas-rgb scenes list` shows the scenes with the active one marked, `canvas-rgb scenes set <name>` sets one by name (case does not matter), and `canvas-rgb status` names the active scene (#310)
- Command line: `canvas-rgb effects activate <effect> --group <name>` plays the effect on the groups of the active scene it names, whether the group comes before or after the effect's properties (#310)
- Patterns: paint the colour of every LED of a device, and see each stroke on the real lights. (#339)
- Effects: New effect offers Stack, Pattern or Code; a pattern is built on one of your devices and lives in the library. (#339)
- Scenes: patterns appear in a group's effect picker, marked when they fit, and a stretched device says so. (#339)
- The MonsGeek keyboard shows each key's own colour when the lights hold still for a couple of seconds, keeps that picture across a restart, and touches its flash only a few times a day at most; moving effects stay one colour. (#312)

### Changed

- Chains: the daemon can hold a header while the app asks what is plugged into it, and puts the length back if the window closes. (#338)
- Chains: set up a header's parts in one commit that either lands whole or leaves everything as it was. (#338)
- Effects: a draft previews on the groups of the active scene that play its effect, or on every light as one group when no group plays it, and leaving the editor puts the active scene back (#310)
- Effects: a stack's areas follow the group it plays in, so a layer over a device or a zone outside that group says "not in this group" instead of painting the wrong lights (#310)
- Effects: a stack a group of any scene plays is not deleted without `--force`, and the refusal names the scenes it is in (#310)
- Effects: the change of the running effect's properties is refused while the editor's draft holds the lights: the draft is the editor's unsaved work, and its values are changed in the editor, not with this route (#310)

### Fixed

- Lights: the lights API answers its edges the way the rest of the API does. A light whose run starts past the end of its zone has no LEDs, a light of a device that has no such zone is named after the device, a change that changes nothing leaves the file on disk alone, and a patch the route cannot read (an unknown arrangement, say) is refused with the API's own error shape instead of a bare line of text (#310)
- `canvas-rgb`: a command that cannot reach the daemon, or is never answered, now fails with a message that says which it was instead of waiting on the machine: a request gives up after 5 s to connect and 120 s in all, a connect that failed is tried three times (nothing was sent), a daemon that took the connection and went quiet says it did not answer within the limit, and an answer that cannot be read is a failure rather than an empty success (#328)

### Removed

- The per-LED walk and the onboarding session. Chain setup replaces them. (#338)
- Layout, its placement canvas and the part-placing setup. Saved layouts become scenes. (#310)

## [0.13.1] - 2026-11-11

### Fixed

- Fans: a CPU hot limit near the idle temperature (a 50 °C line on a 7800X3D that idles at 50) holds the line from below instead of leaving it: the hold aims a degree under the line, and any reading at or under the line settles at a proportional answer instead of climbing to 100 %. A reading over the line winds up at least as fast as the closed loop always did, with no ceiling, so a real heat event is never answered slower than before. The page warns that a CPU limit at or below 60 °C runs the fans hard (#297)
- Devices: Try again now rescans (it sends `?rescan=1`, and while it runs with no device listed yet the page shows the loading placeholder), and the daemon answers a rescan by reading OpenRGB's device list again instead of returning the list it held. A rescan OpenRGB does not answer within 5 s reports that failure, in the onboarding's Rescan too, and the lights keep moving while it waits (#233, #230)
- Devices: a rescan against an OpenRGB that went silent sends its request at once instead of waiting out the reply timeout first, so it still answers within its 5 s budget. A frame for a controller whose zone is being resized is skipped while the resize runs, instead of reaching OpenRGB with the old zone size, and a frame write that is given up on no longer leaves a half-written packet on the OpenRGB connection (#233)
- Devices: an OpenRGB request that goes out and is never answered now drops the OpenRGB connection instead of leaving a late reply to answer the next request: the daemon reconnects and reads the devices again, and the lights pause for that reconnect (a request OpenRGB never answers, or one the daemon gave up on). A zone resize that is cancelled (the client goes away in the middle of the change) no longer leaves that controller's frames skipped for the rest of the session (#233)
- Fans: setting the "don't exceed" temperature no longer puts the fans back on BIOS, the header editor keeps the mode and curve points being edited while the page refreshes, and the daemon now asks the service for the fan config it holds rather than reading the service's own file (#295)
- Effects: the onboarding greeting's restore no longer lands over a just-re-activated onboarding effect when the timer fires in between (#94)
- Command palette: a screen reader is told which row Enter runs, Tab stays inside the palette and focus goes back to the key that opened it, and the short list is the phone's list instead of every window's; while the phone layer sheet is open the palette owns Tab and Escape (the sheet no longer closes with it), and a command that moved focus itself does not have focus stolen back to the palette's opener (#232)
- Effects: an HTML effect that is still rendering now shows that it is loading (the preview, the stack builder's picture, Import and Replace), and a slow tile waits for its picture instead of showing "no picture" after 10 seconds (#296)
- Settings: every panel fits the window with no scroll at 1024x768, 960x1032 and the larger sizes, with a microphone picked or an update waiting; Audio source now sits under Rendering and a short window tightens the rows (#294)
- Fit window: the Fans editor no longer scrolls at 1280x860 or 1024x768, and the Effects inspector no longer scrolls at 1024x768 - both themes, including the taller states (a hot limit set, the curve editor); a short window tightens the editor's rows and field rhythm, flattens the curve, and fits the inspector's property rows (#299)
- Lights and preview: the render loop no longer sleeps through a device or preview that connects just as it decides to sleep, which left an effect dark until the next change (#250)
- Fans: switching to a profile the service does not have, or setting a header mode it refuses, now answers with the service's refusal instead of 200 and no longer saves the new profile name; a hand-edited hot limit in fans.toml under its allowed range is held at the minimum, and one above it falls back to automatic, each with a logged warning (the file is not rewritten at start; the next fan change saves the corrected value); saving a fan profile no longer lets a hot-limit change slip in between its two writes to the service, and a fan service that stops answering now gives 503 instead of freezing config export (#225)
- Effects: a stack that saved but would not start now says so, "Saved, but it did not start", with a Start again key, instead of the title "The stack could not be saved" (#235)
- Stacks: a preview or draft beat no longer waits for the build it has already superseded, and a structure that comes back while its own build is still loading rejoins that build instead of queuing another (#102)
- Effects and stacks: previews and drafts each build at most two at once (a new build past that answers 503 with Retry-After; a beat that only changes values or joins a build in flight is never refused), and a client that goes away mid-build no longer frees a slot the build still holds (#102)

## [0.13.0] - 2026-11-10

### Changed

- Effects: the builder has a library beside the picture (a rail on a wide window, a tray under the picture, a tab on a phone) with Effects and Masks, a search, and a New from code tile; click a tile to add it, drag it onto the picture to place it on the whole canvas, a device, a zone (hold Shift) or a new rectangle, drag it into the layer list to choose its place, and reorder a layer by dragging its grip — with Space and the arrow keys doing the same from the keyboard, and each step said aloud (#257)
- Effects: drag a mask from the library's Masks tab onto a layer's row or onto the picture and that layer wears it, with a mask thumb and a remove x on the row; the picked layer shows a direction arrow to drag around it (Shift snaps to 15°) and a speed pill to scrub, for the effects whose settings have a direction or a speed (#257)
- Effects: the picked layer's builder is five clear sections — effect and blend, area, its own properties, mask and presets — with each number shown as a readout that opens its field on a click; an empty builder is a stage with the library open, a drag outline and three starter stacks, and a starter lands whole in one click and one undo step (#257)

## [0.12.0] - 2026-11-10

### Changed

- Effects: the builder draws a frame for every layer on the picture, so a click picks a layer, Tab and Shift+Tab walk them, Delete removes one, Ctrl+D copies one, Make rectangle turns a whole-canvas or device area into a box you can move, Ctrl+Z takes back a whole drag however long it paused, every frame reads on any picture, a box shows a bar on each side as well as each corner to resize by, and the desk's outlines (Parts, now off to start with) also show while you drag (#257)

### Fixed

- Fans: a header whose speed or duty was not read shows as not read, instead of 0 RPM or 0% (#279)
- Peripherals: a setting the device did not report shows as not read, instead of a made-up value (#276)
- Tooltips stay inside the window instead of running off its edge (#271)

## [0.11.1] - 2026-11-10

### Fixed

- Peripherals: a device you have not let canvas-rgb read no longer shows made-up settings (#264)
- Peripherals and Fans: controls that ran past their panel on narrower windows now fit (#263, #268)
- Devices: the light strip's Size key reads in full instead of "Si" (#273)

## [0.11.0] - 2026-11-10

### Added

- Effects: give any layer of a stacked effect an animated mask, like a flame over warm white, to shape where it shows (#256)

### Changed

- Waiting looks the same everywhere: a button that sends something keeps its size and shows a small spinner, values and lists that are still loading show a placeholder line instead of "Loading…", "0 connected" or a made-up neutral value, effect pictures show a blank tile until the first frame arrives, and nothing flashes when the answer is quick. (#258)
- Fans: buttons that are sending a change show a small spinner and keep their size, like the rest of the app (#266)

## [0.10.3] - 2026-11-10

### Fixed

- Peripherals: opening the page no longer pauses the mouse. Its settings are read while you are away from it; until then the page says so, and Read again reads them now (#127)

## [0.10.2] - 2026-11-09

### Fixed

- Fans: "Don't exceed" now speeds the fan up until the temperature is back under your limit, instead of only setting a minimum speed (#255)

### Changed

- The "Updated to" message that greets you after an update now appears in the corner with the rest of the app's messages: it shows the new version, offers What's new, goes away by itself after a few seconds, and stays put while you point at it. (#168)

## [0.10.1] - 2026-11-08

### Fixed

- The White effect's warm whites now look as warm on the lights as a lamp set to the same number: 1800 K is a deep amber instead of a yellow-white. (#50)
- Each device now has a white balance in Devices, so one white looks the same on every light, and Settings has a Warmth control that shifts every effect warmer. (#50)

## [0.10.0] - 2026-11-08

### Added

- Experimental builds can switch the editor: the tray menu and Settings then offer the React editor or the GPUI editor, and the tray opens the one you picked. A stable build always opens the React editor. (#202)
- Fans: mark a header Not on my board, or Show anyway on a header the board list hides. The word is kept per header, so "Use the board list" gives the decision back to the board. (#146)
- A new White effect sets the lights to a white of the warmth you pick, from candle-warm 1800 K to cool 6500 K, using the same numbers as the Govee lamps. (#50)

## [0.9.0] - 2026-11-06

### Added

- Settings has an Audio source panel: pick which output or input the audio-reactive effects read (Follow the Windows default, a loopback output, or an input — audio effects read the picked input whenever an audio effect is active, and Listen tests it live), and see a live test of what the device is delivering — a level meter, a dB figure and the spectrum bands — so you can tell at a glance whether sound is reaching the lights. (#166)
- Fans: set how hot is too hot for your CPU, GPU and board sensors. The curve chart draws a "Don't exceed" line (74 °C for a 7800X3D, worked out from the part's rated maximum), which you can drag or type; "Reset to automatic" puts it back. Past the fixed safety ceiling (84 °C on the 7800X3D) every manual header on that sensor runs at full speed, whatever the curve says. (#130)
- Settings gains an Experimental builds switch: the tray then also offers the unstable test builds. Turning it off keeps the build you have until a newer stable release comes out. (#203)

### Changed

- Menus, popovers and drags now move the way the finger expects: panels grow out of the button that opened them and fold back into it, a part dragged past the edge of the desk stretches with growing resistance and settles back on release, and picking a new item in a list or a tab slides one marker across instead of blinking it off and on. Saved and applied controls pulse once to say it went through, word and icon swaps cross-fade instead of jumping, and a new colour wipes in over the old one. All of it stops when your system asks for less motion. (#187)

### Fixed

- Integer audio (16/24/32-bit PCM) is now decoded correctly instead of being read as float, so an endpoint that delivers PCM no longer sounds like garbage to the lights. (#193)

## [0.8.4] - 2026-11-06

### Fixed

- Effects and Peripherals: a failed change no longer disappears when a later read succeeds. The message that the change did not reach the effect or the device stays on screen until the next attempt, and each peripheral keeps its own message, so one device's read cannot hide another device's failure. Edits made while a device is being read are no longer dropped when that read lands, and a change you started on one device can no longer be sent to another device you switched to. (#156)
- Audio Spectrum is no longer dim and stuck at the bottom of your layout: at normal music volume the bars now rise about two thirds of the way up, so every light joins in, not just the keyboard. The default Sensitivity is now 100; an effect you saved with a higher Sensitivity keeps it and will reach the top on loud music. The log now names the audio format instead of saying "unknown". (#188)

## [0.8.3] - 2026-11-05

### Changed

- Notifications no longer cover the page or vanish before you can read an error: at most three at a time, errors stay until dismissed, and messages already shown next to a control are no longer repeated as a pop-up. (#168)
- Log: the identify line now says "1 other device" in the singular and names the zone and the LED it lit instead of a flat LED number. The service's OpenRGB stop line now says the daemon was told to stop (its exit is not waited on), and says when the daemon had already exited. (#86, #87)

### Fixed

- A slow start (a busy logon, a cold disk) no longer gets the daemon killed and counted as a crash: it now has 30 s to say it is up. The boot color is painted while it starts, so the lights are not left dark. (#163)
- Effects: the code editor's preview no longer waits up to an hour when the daemon is busy, and no longer sends a request it no longer needs. A busy answer now waits at most 30 seconds, a second busy answer replaces the retry that was waiting instead of adding to it, and a preview that a newer one has superseded is no longer rendered. (#97)
- Audio Spectrum and Screen Ambience now receive the audio and the screen: the daemon never connected its capture to the lights, so both effects stayed dark. (#1)
- Service: shutting down or restarting Windows no longer logs the daemon as crashed or stops it from restarting. A daemon that ended with its session (the user logged off, or Windows tore the session down) is not a crash: nothing is written black, the restart waits for the session to end, and the next logon starts the daemon again. A console session that changes, or a logon after a logoff, counts as a new session only once it has settled and has a user in it, so a session id that flickers or a user token that failed to be read once no longer clears the crash limit, and a daemon that quit on purpose is replaced when the next user logs on. (#6)
- Peripherals: the message that a change did not reach the device now stays on screen. A device read that lands after the failed change no longer hides it, so the change is not left looking as if it went through. (#151)
- Stacks: the daemon now refuses a layer area that runs off the canvas, naming the layer and the edge. A stack saved before this still loads and looks the same, and the editor fits such an area to the canvas the next time it saves, so the stack saves again. (#118)
- Stacks: the daemon's memory no longer grows with every editor page load. The stack preview and the stack draft now remember only the pages that are still talking, and a page that fell out of that memory still loses the lights to a newer page instead of taking them: it keeps losing for up to 9216 more page loads, and is treated as a new page after that. (#102)
- After an effect crashes, the lights get their frame back when they need one: turning the output off and on again, waking the PC from sleep, or plugging a device in now sends the last frame the effect drew (black if it never drew one) instead of leaving the lights black or on a stale frame. (#145)
- Fans: `canvas-rgb fans status` now says "not on this board" for a header that is not wired up, instead of showing it as a BIOS header that refused the asked curve. The other rows read as before, and `--json` still carries the availability of every header. (#153)
- Effects: importing a config while the editor's draft is on the lights now ends that draft and puts the effect that was in force back, so the draft cannot end later and bring back an effect the import replaced. (#94)
- Effects: the editor's source route now refuses an effect file over 1 MiB, the same limit the preview and the draft use, instead of reading a broken file of any size into memory. (#94)
- Service: a user switch that happens at the moment the daemon ends no longer leaves the lights unmanaged for up to a minute: the daemon starts in the new session at once. (#173)

## [0.8.2] - 2026-11-04

### Fixed

- Fan headers that are not on your board no longer show as driveable: they stay in the Headers list as muted "Not on this board" rows, cannot be ticked in bulk, and the service refuses to write them. (#128)
- An effect that crashes while it draws no longer stops the lights for good or flashes a half-drawn frame: the broken effect is skipped, the lights keep its last good frame (black if it never drew one), and picking another effect brings them back. (#99)

## [0.8.1] - 2026-11-04

### Fixed

- The CPU fan no longer flaps between the hot-floor speed and the curve speed when the temperature hovers near 50 °C: the hot floor now stays on from the first hot reading until the temperature has been below 50 °C for 60 s, a hotter CPU still raises the fan at once, and the fan steps down only once the temperature has fallen well below its last peak or the 60 s hold has passed. (#17)

## [0.8.0] - 2026-11-03

### Added

- The left rail can now be dragged to a new width: a handle on its right edge, the arrow keys for a step (Shift for a bigger one), Home and End for the bounds, and a double-click to put it back to 200 px. The width is remembered, and the rail never narrows the page below the width its layouts are fitted to. (#126)

### Changed

- Every pane that scrolls now shows the same thin scrollbar, in the app's own colours in the dark and light themes, instead of the browser's plain grey bar. (#92)
- Rainbow Wave's Direction is now a direction dial instead of a slider; saved waves keep their direction. (#121)

### Fixed

- Fans: a header handed back to BIOS no longer pushes the Mode and Last 60 s columns out of the Headers table. Its reason now wraps under the name, and the name and the "Handed back to BIOS" label have a gap between them. (#114)
- The "Updated to" banner no longer stays over the page: opening What's new counts as seen and dismisses it, it is never drawn on the Updates page, and it leaves on its own after the toast timeout or on the first navigation. (#125)
- The What's new notes, Settings, Peripherals and Effects panels now scroll at every window width, so the end of a long list can be reached instead of running off the bottom of the window. (#124)
- A fan that is slow to answer a write no longer causes the service to restart a healthy daemon for missed heartbeats. (#129)
- Opening Peripherals no longer makes the mouse pointer stutter each time: canvas-rgb reads the mouse once and keeps its settings, and a Read again key reads it on demand. (#7)
- The Effects gallery no longer slides under the Properties panel between about 721 and 752 px wide: its last rows scroll inside the gallery and the favourite stars stay in their tiles. (#132)

## [0.7.0] - 2026-11-02

### Added

- On the Fans page you can tick several headers and set them all at once: BIOS, one Fixed %, or a copy of another header's curve. Each header keeps its own floor, the Details list shows what each one did and runs at afterwards, a header the daemon handed back to BIOS is left as it is and named as skipped, and a tach-only header cannot be ticked. On a phone, a Select key turns the header list into tick boxes. (#110)

### Changed

- On a stack's preview you can now drag a layer's rectangle area to move it and drag its corners (or edges) to resize it, the way parts move on the Layout page, and the arrow keys nudge it (Shift for 10). The area picker stays for other areas and exact numbers. (#104)
- Gradient's Angle is now a direction dial instead of a colour wheel; saved gradients keep their angle. (#106)

### Fixed

- A scrolling Gradient now flows color 1 → color 2 → color 1 and back instead of jumping between the two colors, and Scroll Speed back at 0 leaves no line behind; the full round trip takes twice as long as the old one-way scroll. (#107)
- Dragging a slider cap now moves the value instead of showing the browser's no-drop cursor: a press on a slider never starts a native drag or a text selection. (#105)
- Editing a fan curve no longer makes the editor panel jump or flash a scrollbar. The note on why canvas-rgb changed a fan now sits in its own reserved spot under the chart, names the fan, and never pushes the points down; "Applying" and any error share a reserved line beside it. (#109)
- The stack's name field is full width again. (#108)

## [0.6.0] - 2026-11-02

### Added

- If you write effects yourself, you can now edit an effect's code in the app and see it run before you save it. (#2)
- A saved stack shows in the effect library and can be switched on. (#95)
- You can now build your own effect by stacking effects as layers, each with its own area and blend. (#95)
- You can now build and tune an effect stack on a phone. (#95)

## [0.5.0] - 2026-11-01

### Changed

- At the usual window sizes every editor screen now fits without the page scrolling, so what you act on stays in view. (#67)

## [0.4.2] - 2026-11-01

### Fixed

- An update that fails before it copies any new files now starts canvas-rgb again when it was running, so your fans do not stay on your motherboard's own settings. (#65)
- Removing canvas-rgb now says what it really removed, instead of always saying nothing was removed. (#64)

## [0.4.1] - 2026-11-01

### Security

- Setup and updates now refuse to install canvas-rgb into a folder that other people on the PC could change, and the default folder keeps working. (#46)

### Fixed

- An effect that did not show up because the PC was busy (a game loading, for example) is no longer treated as broken: canvas-rgb tries it again, and an effect saved at a busy moment is kept. (#56)
- After the PC wakes from sleep, canvas-rgb tells the RAM to take the running effect again right away. (#5)
- When the app crashes while its log is busy, it now tries harder to record the crash in the log before it closes. (#36)

## [0.4.0] - 2026-11-01

### Fixed

- Updating and uninstalling stop OpenRGB first, and when they cannot, they leave the OpenRGB folder as it was instead of leaving it broken. (#60)
- Effects whose files have a small mistake in them still load and run, with a warning, instead of disappearing. (#16)
- The effect library renders at most two previews at a time, even if you leave the page while they load. (#16)
- An effect whose preview fails is not retried on every visit; one that only timed out because the PC was busy is tried again later. (#16)
- Effect previews look the same on every PC, instead of coming out dimmer on a busy one. (#16)
- On a phone-sized window the bottom bar fits: every page is reachable and the current page's name is never cut off. (#42)

### Changed

- Every effect's preview now passes a quality bar: it fills its tile and loops without a jump. Rainbow Wave, Fire, Rain, Breathing, Aurora, Audio Spectrum, Screen Ambience, Wet Smear and Palette Knife were redone to pass it. (#16)
- An effect's preview is the same picture every time it is drawn. (#16)

## [0.3.0] - 2026-10-31

### Changed

- Every page now loads the same way, with a placeholder shaped like the page, so pages barely move when their content arrives. (#11)
- Every error says what went wrong in plain words and has a Try again button; the details are tucked behind "Details". (#11)
- Reading a mouse's settings shows what it is doing ("Waking the mouse", "Reading settings, 3 of 5"). (#11)
- A request that never answers now gives up and says so, instead of loading forever. (#11)
- The Updates page says so when the tray does not answer, instead of waiting forever. (#11)
- The Layout page no longer offers to open a layout that does not exist. (#11)
- The app says "canvas-rgb" instead of "the daemon". (#11)

## [0.2.0] - 2026-10-31

### Added

- Updates install with no permission prompt when the canvas-rgb service is running: the tray hands the downloaded installer to the service, which checks its signature and version again and runs setup itself. Without the service, the update asks for permission as before. `canvas-rgb update --file <installer> --sig <installer.sig>` does the same from the command line. (#43)
- Your own presets for every effect: save the current values under a name, apply, update, rename, duplicate and delete them (with Undo) from the Effects view. A key lights when the values match a preset, turns amber when they move off it, and the preset's name shows beside the effect's in the status strip and on the deck. Applying a preset now starts from the effect's defaults instead of the last saved values, and deleting an HTML effect asks whether to keep or delete its presets. (#9)

### Fixed

- Updating from the tray brings the tray back running as you, not elevated: the tray starts Setup without administrator rights and Setup asks for permission itself, so Setup can start the tray again as you (Inno's Setup is `asInvoker` and elevates itself). A declined prompt is meant to read as declined, not as a failed install. Both are pending one real update. (#28)
- The daemon should no longer open a console window at logon or run twice (pending one real logon). Setup stops writing the logon entry that started it from Explorer and deletes the one older installs left behind, and the daemon is a windowless program. (#6)
- The fan service waits for you to log on instead of counting "no user yet" as three crashes, so the daemon can start at logon after a reboot instead of staying down with the lights black. A logoff or a switch to another user's session moves the daemon without counting a crash; the logon screen alone does not take it away. Tested on fakes; pending one real logon and logoff. (#6)
- A fan on a curve should hold a steady speed while the CPU temperature hovers, instead of flipping between two speeds every second (shown on the fake chip; pending a check on the real fans). It speeds up at once when the temperature rises, and slows down only after the smoothed temperature has fallen 5 degrees below the level that set the speed, or after a minute if the curve then asks for at least 3 percent less; until then it may run up to 2 percent above the curve. (#17)
- After the PC wakes from sleep, the fan profile comes back. The service now hears sleep and wake, holds every fan write, including a profile you apply by hand, for 5 seconds after the wake while the firmware lets go of the fan controller, then applies the profile again. If a sleep notice arrives and no wake notice follows, the hold ends on its own after about a minute. Before, a write during the wake could trip the safety handback, which kept the fans on BIOS until you applied a profile by hand. A failed duty check now logs every reading and the mode bit. (#29)
- Peripherals reuses one scan of the USB devices for 2 s (plus one extra rescan when a device is not found) and shares a recent settings read between requests, instead of rescanning on every step; this may reduce the pointer stutter while it loads (cause not confirmed). (#7)
- In the layout editor, the part under the pointer is the one that moves: parts inside the case, offline parts and parts near its edge no longer drag the whole case, and moving the case carries everything inside it. Alt-click picks the part underneath. (#3)
- Uninstalling with an unreadable SignalRGB restore record says so, keeps the record, finishes the other steps (in the Inno uninstaller too) and prints the service name and command to restore SignalRGB by hand, instead of skipping the restore and saying it finished. (#24)
- After the PC wakes from sleep, the RAM's direct mode is sent again on wake and every 10 seconds while lights stream. Re-sending the mode brought the sticks back from their built-in rainbow on real hardware (by hand, twice); the automatic path after a wake is pending a real wake. The ROYUAN keyboard gets its direct mode again on wake too. The daemon now listens for sleep and wake through a callback instead of a message-only window, which Windows documents as receiving no broadcasts; confirmation on a real wake is pending. (#5)

### Changed

- The Displays preview draws the decimal point in its own slot between the digit cells (`4` `6` `.` `9`), not inside a cell; the row keeps its shape while the number counts. (#8)
- Dragging a slider moves its cap and fill with the pointer, pixel for pixel, between steps; the value itself stays on the slider's steps and the cap settles onto the chosen step on release. (#13)

## [0.1.3] - 2026-10-29

### Fixed

- Toasts in the editor go away after a few seconds again instead of staying on screen. (#12)

## [0.1.2] - 2026-10-29

### Fixed

- Displays shows the ZEUS CAST notice only while ZEUS CAST is running, and the display reads "waiting for ZEUS CAST" then. (#14)
- The boot colour waits until OpenRGB has found your devices, so it lands on them instead of on nothing. Devices OpenRGB announces within 15 s of the first write get the colour too; the log says how many were still unpainted when that window closed. (#18)
- The daemon writes why it stopped to its log: a quit, closing its window, logoff, shutdown, a panic, or a port that is taken. The service logs every time it ends the daemon and names exit codes such as `0xC0000142 STATUS_DLL_INIT_FAILED`. (#19)

## [0.1.1] - 2026-10-29

### Added

- canvas-rgb checks for a newer release once a day and installs it when you click Update now. (#21)

## [0.1.0] - 2026-10-29

The first release.

### Added

- One layout for every device: an effect paints across the whole case as a single picture.
- Fourteen built-in effects, and SignalRGB-format HTML effects loaded from
  `%APPDATA%\canvas-rgb\effects\` or imported with `canvas-rgb effects import`.
- Lighting through OpenRGB and native adapters (the ROYUAN MonsGeek keyboard).
- Fan control on the NCT6687D chip through PawnIO: curves, fixed speeds or BIOS control per header,
  saved as named profiles, with BIOS taking every fan back on a shutdown, a panic or a lost sensor.
- The GAMDIAS CHIONE pump display, showing a temperature or a fan speed.
- Settings for the Attack Shark X6 mouse and the 8BitDo Ultimate 2 controller.
- The editor, the tray app, the `canvas-rgb` CLI and the Windows installer.

[Unreleased]: https://github.com/iAmChumby/canvas-rgb/compare/v0.24.0...HEAD
[0.24.0]: https://github.com/iAmChumby/canvas-rgb/compare/v0.23.0...v0.24.0
[0.23.0]: https://github.com/iAmChumby/canvas-rgb/compare/v0.22.0...v0.23.0
[0.22.0]: https://github.com/iAmChumby/canvas-rgb/compare/v0.21.3...v0.22.0
[0.21.3]: https://github.com/iAmChumby/canvas-rgb/compare/v0.21.2...v0.21.3
[0.21.2]: https://github.com/iAmChumby/canvas-rgb/compare/v0.21.1...v0.21.2
[0.21.1]: https://github.com/iAmChumby/canvas-rgb/compare/v0.21.0...v0.21.1
[0.21.0]: https://github.com/iAmChumby/canvas-rgb/compare/v0.20.0...v0.21.0
[0.20.0]: https://github.com/iAmChumby/canvas-rgb/compare/v0.19.0...v0.20.0
[0.19.0]: https://github.com/iAmChumby/canvas-rgb/compare/v0.18.1...v0.19.0
[0.18.1]: https://github.com/iAmChumby/canvas-rgb/compare/v0.18.0...v0.18.1
[0.18.0]: https://github.com/iAmChumby/canvas-rgb/compare/v0.17.0...v0.18.0
[0.17.0]: https://github.com/iAmChumby/canvas-rgb/compare/v0.16.0...v0.17.0
[0.16.0]: https://github.com/iAmChumby/canvas-rgb/compare/v0.13.1...v0.16.0
[0.13.1]: https://github.com/iAmChumby/canvas-rgb/compare/v0.13.0...v0.13.1
[0.13.0]: https://github.com/iAmChumby/canvas-rgb/compare/v0.12.0...v0.13.0
[0.12.0]: https://github.com/iAmChumby/canvas-rgb/compare/v0.11.1...v0.12.0
[0.11.1]: https://github.com/iAmChumby/canvas-rgb/compare/v0.11.0...v0.11.1
[0.11.0]: https://github.com/iAmChumby/canvas-rgb/compare/v0.10.3...v0.11.0
[0.10.3]: https://github.com/iAmChumby/canvas-rgb/compare/v0.10.2...v0.10.3
[0.10.2]: https://github.com/iAmChumby/canvas-rgb/compare/v0.10.1...v0.10.2
[0.10.1]: https://github.com/iAmChumby/canvas-rgb/compare/v0.10.0...v0.10.1
[0.10.0]: https://github.com/iAmChumby/canvas-rgb/compare/v0.9.0...v0.10.0
[0.9.0]: https://github.com/iAmChumby/canvas-rgb/compare/v0.8.4...v0.9.0
[0.8.4]: https://github.com/iAmChumby/canvas-rgb/compare/v0.8.3...v0.8.4
[0.8.3]: https://github.com/iAmChumby/canvas-rgb/compare/v0.8.2...v0.8.3
[0.8.2]: https://github.com/iAmChumby/canvas-rgb/compare/v0.8.1...v0.8.2
[0.8.1]: https://github.com/iAmChumby/canvas-rgb/compare/v0.8.0...v0.8.1
[0.8.0]: https://github.com/iAmChumby/canvas-rgb/compare/v0.7.0...v0.8.0
[0.7.0]: https://github.com/iAmChumby/canvas-rgb/compare/v0.6.0...v0.7.0
[0.6.0]: https://github.com/iAmChumby/canvas-rgb/compare/v0.5.0...v0.6.0
[0.5.0]: https://github.com/iAmChumby/canvas-rgb/compare/v0.4.2...v0.5.0
[0.4.2]: https://github.com/iAmChumby/canvas-rgb/compare/v0.4.1...v0.4.2
[0.4.1]: https://github.com/iAmChumby/canvas-rgb/compare/v0.4.0...v0.4.1
[0.4.0]: https://github.com/iAmChumby/canvas-rgb/compare/v0.3.0...v0.4.0
[0.3.0]: https://github.com/iAmChumby/canvas-rgb/compare/v0.2.0...v0.3.0
[0.2.0]: https://github.com/iAmChumby/canvas-rgb/compare/v0.1.3...v0.2.0
[0.1.3]: https://github.com/iAmChumby/canvas-rgb/compare/v0.1.2...v0.1.3
[0.1.2]: https://github.com/iAmChumby/canvas-rgb/compare/v0.1.1...v0.1.2
[0.1.1]: https://github.com/iAmChumby/canvas-rgb/compare/v0.1.0...v0.1.1
[0.1.0]: https://github.com/iAmChumby/canvas-rgb/releases/tag/v0.1.0
