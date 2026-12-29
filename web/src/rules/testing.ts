import { readFileSync } from "node:fs";
import { initSync } from "piggy-rules";

// The tests use the real rules. There is no server here that could send the file.
initSync({ module: readFileSync("../crates/rules/pkg/piggy_rules_bg.wasm") });
