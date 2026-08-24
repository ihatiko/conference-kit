# Vendored Pdfium

Dynamic library from https://github.com/bblanchon/pdfium-binaries/releases,
release `chromium/8009`, artifacts `pdfium-mac-arm64.tgz` and
`pdfium-mac-x64.tgz`. This source only ships dynamic libraries for macOS —
there is no static `.a` build available — so Presenter Kit binds to Pdfium
at runtime rather than linking it at compile time. Extracted
`lib/libpdfium.dylib` into `arm64/` and `x64/` respectively. Re-vendor by
re-downloading the same release for both architectures if Pdfium needs to
be upgraded.
