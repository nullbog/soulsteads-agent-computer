# Contributing to Agent Computer

You’re welcome here. You don’t need to know the whole codebase or write code to help: a clear bug report, a tested example, or a documentation correction is enough.

## A good first contribution

Try a disposable workspace, improve a setup note, or add a small test for persistent files or browser handoff. The core tests do not require KVM.

Start from the [workspace quickstart](README.md#try-the-lifecycle-from-source). For KVM-specific changes, use the [microVM guide](docs/microvm.md) and a disposable guest.

If you’re not sure where to start, open an [issue](https://github.com/soulsteads/soulsteads-agent-computer/issues) with what you tried and what you’d like to change. For a small, obvious fix, it’s fine to open a pull request directly. For a larger design or behavior change, start a discussion in an issue before investing a lot of time.

## Send a pull request

1. Fork the repository and create a branch from `main`.
2. Keep the change focused. Include a test or docs update where it will help the next person.
3. Open a PR against `main`. Say what changed, why, and what you verified. Link the issue if there is one. A draft PR is fine, especially if you want feedback early.

Name the runtime, host OS, and what you ran against a real guest rather than a test double. Keep test artifacts synthetic; do not upload browser profiles or secret files.

For a bug report, include the version or commit, the steps to reproduce, and what you expected instead. Use disposable data. Don’t post access tokens, private logs, or security-sensitive reproductions in a public issue; ask a maintainer how to share them privately.

## Check your change locally

The Rust checks below use the same toolchain as CI: Rust 1.88.0 with `rustfmt`. With `rustup` installed, run these commands from the repository root:

```sh
rustup toolchain install 1.88.0 --profile minimal --component rustfmt
cargo +1.88.0 fmt --check
cargo +1.88.0 test --locked
```

For browser-viewer changes, install Node.js 22 or later and run:

```sh
node --test tests/browser-viewer.test.mjs
```

You don’t need to run the whole CI matrix for a first PR. If you couldn’t run a relevant check, just say which one and why. See the [CI workflow](.github/workflows/ci.yml) for the full setup. Contributions follow the repository’s [license](LICENSE).
