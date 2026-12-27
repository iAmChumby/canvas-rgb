# `cause:bad-file-part`: a part of an effect file that cannot be read takes the whole effect away

An effect file is a small HTML document: a head with tags and a body with a script. The
runtime reads the tags and the script, and a part it cannot read must not take the rest of
the file with it. A part that is ignored is reported as a warning, and the effect loads and
runs without it.

- [#16](https://github.com/iAmChumby/canvas-rgb/issues/16): a `<meta property>` tag the file
  describes badly (a color with no default or a bad one, a combobox with no values) made
  `HtmlEffect::from_source` fail, so the effect was gone from the library and from the
  lights, with only a warning in the log (`crates/canvas-html/src/lib.rs`). The same class
  had already taken a `<meta thumbnail>` tag with a bad attribute away.
- **Class fix:** done (#16). One helper builds the warning for an ignored part
  (`ignored_part`), and both kinds of part use it: a property tag that does not parse and a
  tile tag that does not parse. The property is dropped from the schema (the editor shows
  one property less) and the effect runs. Two tests over both kinds
  (`crates/canvas-html/tests/effects.rs`: `a_bad_property_meta_is_ignored_with_a_warning_and_the_effect_still_runs`
  and `a_bad_thumbnail_meta_is_ignored_with_a_warning_and_the_effect_still_runs`), and the
  daemon lists the warnings as problems in `canvas-rgb effects check --strict` (and as notes without `--strict`).
- Sibling (#16, found in review): a number property with a minimum above its maximum, or a
  `NaN` or infinite minimum, maximum or default, loaded with no warning and then panicked in
  `f64::clamp` when the property was set. It is the same class (a part of the file that cannot
  be used, not reported): `property_kind` now returns an error for it, so it takes the
  ignored-with-a-warning path above. The same test lists the three cases.
- Siblings (#668, found by the #643 fuzz): a number property's `step` and a hue property's
  default were read without the finite test that covered the number's `min`, `max` and default,
  so `step="NaN"` or a hue `default="NaN"` loaded with no warning. The hue default reached the
  effect's globals and the API as JSON `null`; the step reached the editor's slider, which
  divides by it (zero gives NaN) and multiplies by it (a negative step moves the cap the wrong
  way). Fixed as one helper, `numeric_attr` (`crates/canvas-html/src/lib.rs`), that every
  numeric attribute of a property tag goes through — a number's `min`, `max`, `step` and
  default, and a hue's default. A non-finite value drops the property with the ignored-part
  warning from above. A `step` of zero or below is kept, because a third-party file that ships
  `step="0"` should not lose its control: the step becomes the default (`1`), and a second
  helper, `kept_part`, pushes a warning that names the property and says the step was not above
  zero and 1 was used. A value that is not a number at all keeps its documented fallback (a
  number default falls back to `min`). Tests:
  `tests::break_a_non_finite_hue_default_or_step_loads_silently` covers each attribute with
  `NaN`, `inf`, `-inf`, `Infinity` and `1e999`;
  `a_step_at_or_below_zero_keeps_the_property_with_the_default_step_and_a_warning` covers
  `step="0"` and `"-1"` (the property, step 1, the unchanged default and one warning);
  `a_bad_property_meta_is_ignored_with_a_warning_and_the_effect_still_runs` covers the ignored
  warning, the dropped property and the effect still running. Sibling search (a number from a file):
  `canvas-effects` `props_util`'s `number`, `hue` and `angle` already refuse a non-finite value
  and fall back to the schema default; the thumbnail's `warm_up`, `loop`, `crossfade` and
  `props` values are checked in `thumbnail_recipe`, and the daemon clamps the recipe again; a
  live value is held to its range and replaced when it is not finite (`HtmlEffect::init`); the
  default overrides are JSON, which carries no `NaN`, and every daemon caller passes an empty
  map. Left: the effect's own script numbers (`js.rs`) belong to the program, not to a property
  value.
- Sibling (#912): a hand-edited `fans.toml` curve point whose temperature was `NaN`, infinite,
  or outside -40 to 150 °C loaded with no warning and then broke fan reads (the NaN serialized
  to `null` the daemon cannot parse), while the fans followed the broken curve's ends.
  `curve_temp_ok` (`crates/canvas-proto/src/fans.rs`) is the one check every save path runs, and
  one pure repair, `repaired_fan_mode` in the same file, fixes a loaded curve toward the faster
  fan: it applies only to a curve with a temperature outside -40 to 150 or not a number (a curve
  with only duplicate-but-valid temperatures is left as it is); any NaN, or points not strictly
  rising as written, becomes fixed at 100% (never automatic, never re-sorted); otherwise points
  clamp to the bounds, a bound takes the faster of the percents clamped onto it and the written
  curve priced at the bound rounded up, and one point left becomes a flat curve at its percent
  (it keeps its sensor, and with it that sensor's overheating protection), so the repaired curve runs at least as fast as the written one at every temperature. The service
  repairs at load (`correct_curve_temps` in `crates/canvas-svc/src/fans.rs`, beside the hot-limit
  correction) and copies the file as written aside before the first repaired config can be
  saved over it, naming the copy in the one WARN per repaired header; the config import repairs
  an exported bundle the same way before it validates, so a 0.24.0 export still imports, while
  saves stay refused. Tests:
  `issue912_a_saved_curve_temperature_outside_the_range_is_repaired_towards_faster` compares
  speeds at every whole temperature from -45 to 155 over the review curves (NaN, both
  infinities, -50, 200, unsorted, single point), and
  `curve_temperatures_must_be_finite_and_in_range` covers the save-side refusal.
- **How to check a new part of a file:** read it into a value, and on a bad one push a
  warning and carry on. Never `?` out of the loader.
