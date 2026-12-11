//! Hints for the known causes of a failed build, found by the lines they leave
//! in its `build.log`.

use super::prerequisites::{Family, Item, block};

/// Every hint whose line appears in `log`, in a fixed order.
pub fn hints(log: &str, family: Family) -> Vec<String> {
    let mut hints = Vec::new();
    if log.contains("Could not find `protoc`") {
        hints.push(missing(Item::Protoc, family));
    }
    if log.contains("Unable to find libclang") {
        hints.push(missing(Item::Libclang, family));
    }
    // cc-rs words a missing compiler in two ways, depending on its version.
    // Only Windows builds ask for a MinGW gcc; elsewhere it is the C compiler.
    if log.contains("Is `gcc` installed?") || log.contains("failed to find tool \"gcc\"") {
        let item = match family {
            Family::Windows => Item::Gcc,
            _ => Item::BuildTools,
        };
        hints.push(missing(item, family));
    }
    // GCC quotes the name with ' or with typographic quotes, by locale.
    if log
        .lines()
        .any(|line| line.contains("uint64_t") && line.contains("has not been declared"))
    {
        hints.push(
            "The C++ standard library here is newer than RocksDB 8.5 in this build expects (GCC 15 or later)."
                .to_string(),
        );
    }
    hints
}

fn missing(item: Item, family: Family) -> String {
    format!("The build needs:\n{}", block(item, family))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_recorded_failure_lines_map_to_their_hints() {
        let protoc = "  Error: Custom { kind: NotFound, error: \"Could not find `protoc`. If `protoc` is installed, try setting the `PROTOC` environment variable to the path of the `protoc` binary.";
        assert_eq!(
            hints(protoc, Family::Debian),
            [
                "The build needs:\n  protoc, the Protocol Buffers compiler (or PROTOC set to its path)\n    sudo apt install -y protobuf-compiler"
            ]
        );

        let libclang = "  Unable to find libclang: \"couldn't find any valid shared libraries matching: ['clang.dll', 'libclang.dll']";
        assert_eq!(
            hints(libclang, Family::Windows),
            ["The build needs:\n  libclang, which bindgen loads\n    winget install LLVM.LLVM"]
        );

        let gcc_hint = "The build needs:\n  gcc on PATH, for ckb-vm's assembly\n    winget install StrawberryPerl.StrawberryPerl (it includes gcc)";
        let old_cc = "warning: ckb-vm@0.24.14: Compiler family detection failed due to error: ToolNotFound: Failed to find tool. Is `gcc` installed?";
        let new_cc = "  error occurred in cc-rs: failed to find tool \"gcc\": program not found";
        assert_eq!(hints(old_cc, Family::Windows), [gcc_hint]);
        assert_eq!(hints(new_cc, Family::Windows), [gcc_hint]);
        assert_eq!(
            hints(new_cc, Family::Debian),
            [
                "The build needs:\n  a C and C++ compiler and make (cc, c++, make)\n    sudo apt install build-essential"
            ]
        );

        let gcc15 = "warning: ckb-librocksdb-sys@8.5.4: rocksdb/db/blob/blob_file_meta.h:28:7: error: 'uint64_t' has not been declared";
        let gcc15_utf8 = "rocksdb/db/blob/blob_file_meta.h:28:7: error: \u{2018}uint64_t\u{2019} has not been declared";
        for line in [gcc15, gcc15_utf8] {
            assert_eq!(
                hints(line, Family::Debian),
                [
                    "The C++ standard library here is newer than RocksDB 8.5 in this build expects (GCC 15 or later)."
                ]
            );
        }
    }

    #[test]
    fn an_unrelated_failure_has_no_hint() {
        let log =
            "error[E0425]: cannot find value `x` in this scope\nerror: could not compile `foo`";
        assert!(hints(log, Family::Debian).is_empty());
    }

    #[test]
    fn several_causes_give_several_hints() {
        let log = "Could not find `protoc`\nIs `gcc` installed?\n";
        assert_eq!(hints(log, Family::Windows).len(), 2);
    }
}
