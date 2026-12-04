# Sonlo

macOS real-time push-to-talk speech translation workspace (Rust crates + GPLv3 BlackHole virtual mic driver).

## Verification
```bash
export PATH="$HOME/.cargo/bin:$PATH"
./scripts/lint.sh
cargo test --workspace
cargo test --workspace --no-default-features
```
