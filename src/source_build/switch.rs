//! Which installs build from source before any release lookup: every version
//! of a tool that publishes source only, and, with the hidden switch
//! `CKBUP_FORCE_SOURCE_BUILD=1`, any tool that has a build recipe. The switch
//! lets the build path run on hosts that have official archives.

use std::ffi::OsStr;

use crate::tools::ToolSpec;

const SWITCH: &str = "CKBUP_FORCE_SOURCE_BUILD";

/// Whether the switch is on: only the exact value `1` turns it on.
pub fn force_source_build() -> bool {
    is_on(std::env::var_os(SWITCH).as_deref())
}

fn is_on(value: Option<&OsStr>) -> bool {
    value == Some(OsStr::new("1"))
}

/// Whether `tool` builds from source whatever its release publishes.
pub fn builds_first(tool: &ToolSpec, forced: bool) -> bool {
    tool.always_builds() || (forced && tool.build.is_some())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tools::find_tool;

    #[test]
    fn only_the_value_1_turns_the_switch_on() {
        assert!(is_on(Some(OsStr::new("1"))));
        for value in [None, Some("0"), Some("true"), Some(""), Some(" 1")] {
            assert!(!is_on(value.map(OsStr::new)), "{value:?}");
        }
    }

    #[test]
    fn the_switch_applies_only_to_tools_with_a_recipe() {
        for tool in ["ckb-debugger", "ckb-light-client"] {
            let spec = find_tool(tool).unwrap();
            assert!(builds_first(spec, true), "{tool}");
            assert!(!builds_first(spec, false), "{tool}");
        }
        for tool in ["ckb", "ckb-cli", "fnn"] {
            assert!(!builds_first(find_tool(tool).unwrap(), true), "{tool}");
        }
        let moleculec = find_tool("moleculec").unwrap();
        assert!(builds_first(moleculec, false));
        assert!(builds_first(moleculec, true));
    }
}
