# `cause:unclear-state`: the app knows what happened and the person cannot tell

The screen or an answer leaves the person without what happened, or what to do next. The label covers
many surfaces. This file records the closures that have a check; the design rules are in the issues.

## Raw errors in a daemon answer

A handler builds its answer with `format!("could not save ...: {e}")`, so a failed save ends in an
operating-system sentence or an error code.

- [#730](https://github.com/iAmChumby/canvas-rgb/issues/730): the display save and the effect read.
- [#801](https://github.com/iAmChumby/canvas-rgb/issues/801): the other save paths. The class fix:
  - `ApiFailure::logged` (`crates/canvas-daemon/src/api/mod.rs`) sends the raw error to the log, and
    `unwritten` there writes the sentence and next step of a failed save.
  - `no_new_answer_pastes_a_raw_error` (`crates/canvas-daemon/tests/save_errors.rs`) fails when a line
    in `crates/canvas-daemon/src/api/` puts `{e}`, `{error}`, `{err}` or `{message}` into a string and
    is not on its list of answers that are not a failed write. It reads one line at a time: an error
    turned into text another way (`e.to_string()`), or built outside `api/`, passes it.
