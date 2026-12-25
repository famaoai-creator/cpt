# `cpt --version` がビルド元のコミットを示す。Rust の版を固定

- `cpt --version` は `cpt 0.1.0 (commit 1a2b3c4d5e6f)` の形で、ビルド元のコミットを示します。git の無いビルド（配布物を展開したフォルダーなど）では `(commit unknown)` です。ビルドする人がコミットを知っていれば、環境変数 `CPT_BUILD_COMMIT`（16進7〜64桁）で渡せます。まだコミットしていない変更があるかどうかは示しません。
- 出力を `cpt 0.1.0` との完全一致で読んでいたプログラムは、先頭が `cpt <版>` であることで読むように直してください（`projects/cpt-ai` は直してあります）。
- `rust-toolchain.toml` で、ビルドに使う Rust を 1.100.1 に固定しました（rustfmt、clippy、`wasm32-unknown-unknown` を含みます）。rustup を使っていれば、初回に自動で入ります。rustup を使わない環境（Homebrew の rustc など）では、このファイルは読まれず、これまでどおりです。CI は `+stable` をやめ、このファイルの版を使います。
- `.github/dependabot.yml` を足しました。cargo と GitHub Actions の更新を週に1度、pull request で出します。
