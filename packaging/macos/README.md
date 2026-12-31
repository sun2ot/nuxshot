# macOS packaging

The build script accepts both supported Rust targets.

```bash
./packaging/macos/build-app.sh aarch64-apple-darwin
./packaging/macos/build-app.sh x86_64-apple-darwin
```

Each run produces an architecture-labelled `.app`, a zip archive, and a
SHA-256 file in `dist`. The bundle includes the executable, `Info.plist`, the
project license and the generated third-party license inventory.

The current provider uses the macOS command-line capture and pasteboard
bridges. Screen Recording, Accessibility and notification permissions still
need real-device validation. Release signing can be enabled by setting
`APPLE_SIGN_IDENTITY`. Notarization remains a release-environment step because
it requires Apple credentials and team-specific policy.
