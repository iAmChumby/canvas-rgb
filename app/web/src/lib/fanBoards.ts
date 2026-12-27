// The MSI motherboards whose fan headers follow the newer register layout, from
// `crates/canvas-proto/src/fan_boards.rs`. `crates/canvas-proto/tests/fan_boards_ts.rs` reads
// this file and fails when the two lists drift, so the site cannot name a board or count the
// code does not know.

export interface FanBoard {
  name: string;
  code: string;
}

export const OWNER_FAN_BOARD: FanBoard = { name: "PRO B850-P WIFI", code: "MS-7E56" };

export const FAN_BOARDS: readonly FanBoard[] = [
  { name: "PRO B840-P WIFI", code: "MS-7E57" },
  { name: "B840M GAMING PLUS WIFI6E", code: "MS-7E77" },
  { name: "B850 GAMING PLUS WIFI", code: "MS-7E56" },
  { name: "PRO B850-P WIFI", code: "MS-7E56" },
  { name: "B850 GAMING PLUS WIFI6E", code: "MS-7E80" },
  { name: "PRO B850-S WIFI6E", code: "MS-7E80" },
  { name: "B850M GAMING PLUS WIFI6E", code: "MS-7E81" },
  { name: "PRO B850M-A WIFI", code: "MS-7E66" },
  { name: "PRO B850M-P WIFI", code: "MS-7E71" },
  { name: "MAG B850M MORTAR WIFI", code: "MS-7E61" },
  { name: "MAG B850 TOMAHAWK MAX WIFI", code: "MS-7E62" },
  { name: "MPG B850 EDGE TI WIFI", code: "MS-7E62" },
  { name: "MPG B850I EDGE TI WIFI", code: "MS-7E79" },
  { name: "B850MPOWER", code: "MS-7E83" },
  { name: "X870 GAMING PLUS WIFI", code: "MS-7E47" },
  { name: "PRO X870-P WIFI", code: "MS-7E47" },
  { name: "X870E GAMING PLUS WIFI", code: "MS-7E70" },
  { name: "PRO X870E-P WIFI", code: "MS-7E70" },
  { name: "MAG X870 TOMAHAWK WIFI", code: "MS-7E51" },
  { name: "MAG X870E TOMAHAWK WIFI", code: "MS-7E59" },
  { name: "MPG X870E EDGE TI WIFI", code: "MS-7E59" },
  { name: "MAG X870E TOMAHAWK MAX WIFI PZ", code: "MS-7E84" },
  { name: "MPG X870E CARBON WIFI", code: "MS-7E49" },
  { name: "MEG X870E GODLIKE", code: "MS-7E48" },
  { name: "MEG Z890 ACE", code: "MS-7E22" },
  { name: "MEG Z890M ACE", code: "MS-7E23" },
  { name: "MPG Z890 CARBON WIFI", code: "MS-7E17" },
  { name: "MPG Z890M CARBON WIFI", code: "MS-7E18" },
  { name: "MPG Z890 EDGE TI WIFI", code: "MS-7E19" },
  { name: "MPG Z890I EDGE TI WIFI", code: "MS-7E33" },
  { name: "Z890 GAMING PLUS WIFI", code: "MS-7E34" },
  { name: "PRO Z890-P WIFI", code: "MS-7E34" },
  { name: "MAG Z890 TOMAHAWK WIFI", code: "MS-7E32" },
  { name: "PRO Z890-A WIFI", code: "MS-7E32" },
  { name: "PRO Z890-S WIFI", code: "MS-7E54" },
];
