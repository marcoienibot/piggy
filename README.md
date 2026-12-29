<img src="assets/icon.svg" width="64" height="64" alt="">

# Piggy

Piggy is a self-hosted web app for writing a post once and publishing it to many social networks,
through [Buffer](https://buffer.com) and [Postiz](https://postiz.com). It is made for one person,
runs as a single small binary, and installs on your phone and your computer.

It is at an early stage: you can write drafts, with threads, images and videos, on all your devices,
also offline. You cannot publish them yet. [The plan](docs/PLAN.md) says what comes next.

## Build and run

You need stable [Rust](https://rustup.rs) and [Node.js](https://nodejs.org) 24.15 or newer, on macOS or
Linux.

```sh
(cd web && npm ci && npm run build)
cargo build --release
target/release/piggy
```

The web app is inside the binary, so `target/release/piggy` is the only file you need to deploy. Piggy
prints the address to open and a one-time setup code.

| Option | Environment variable | Default |
|---|---|---|
| `--listen` | `PIGGY_LISTEN` | `127.0.0.1:4747` |
| `--data-dir` | `PIGGY_DATA_DIR` | `~/.piggy` |
| `--public-url` | `PIGGY_PUBLIC_URL` | `http://localhost:<port>` |

The public URL is the address you open in the browser. To use Piggy from another device, put it behind
a reverse proxy with HTTPS and set the public URL to that address. `RUST_LOG` sets the log level.

## Develop

Start the server and the web app in two terminals, then open <http://localhost:5173>:

```sh
cargo run -- --data-dir dev-data --public-url http://localhost:5173
cd web && npm ci && npm run dev
```

Before you open a pull request:

```sh
cargo fmt && cargo clippy --all-targets -- -D warnings && cargo test
cd web && npm run format && npm run typecheck && npm test && npm run test:e2e
```

`npm run test:e2e` runs the sync code of several browsers against the server in `target/debug`, so build
that first. [docs/SYNC.md](docs/SYNC.md) explains how the two sides talk to each other.

## Platform rules

`crates/rules` is the only place that knows what each platform accepts: text limits, how characters are
counted, media, threads and required settings. The server uses it as a Rust crate and the browser as
WASM, so both give the same answer.

Build the WASM package with [wasm-pack](https://github.com/wasm-bindgen/wasm-pack)
(`cargo install wasm-pack`), and test it:

```sh
wasm-pack build crates/rules --target web
node --test crates/rules/tests/wasm.test.mjs
```

The result is an npm package with TypeScript types in `crates/rules/pkg`. Vite needs no plugin for it,
but its development server only serves files outside of `web` if `server.fs.allow` lists them. The
Content-Security-Policy of the page has to allow WASM: `script-src 'self' 'wasm-unsafe-eval'`.

```ts
import init, { check } from "piggy-rules";

await init();
const { counts, problems } = check({
  service: "buffer",
  platform: "bluesky",
  segments: [{ text: "Hello 🐷" }],
});
```

`counts[0].overflow_at` is where the text goes over the limit, ready for `text.slice()`.

## License

[MIT](LICENSE)

Created in [T3 Code](https://t3.codes).
