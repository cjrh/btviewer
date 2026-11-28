# Build a native Linux AppImage targeting glibc 2.28.
appimage:
    #!/usr/bin/env bash
    set -euo pipefail

    arch=$(uname -m)
    case "$(uname -s):$arch" in
        Linux:x86_64|Linux:aarch64) ;;
        *) printf 'AppImage builds require x86_64 or AArch64 Linux.\n' >&2; exit 1 ;;
    esac
    for tool in cargo-zigbuild zig appimagetool readelf desktop-file-validate file; do
        if ! command -v "$tool" >/dev/null; then
            printf 'Missing AppImage build tool: %s\n' "$tool" >&2
            exit 1
        fi
    done

    glibc=2.28
    target="$arch-unknown-linux-gnu"
    out="$PWD/target/appimage"
    mkdir -p "$out"
    stage=$(mktemp -d "$out/stage.XXXXXXXX")
    trap 'rm -rf -- "$stage"' EXIT

    cargo zigbuild --release --locked --target "$target.$glibc" --target-dir "$out/build"
    binary="$out/build/$target/release/btviewer"
    required_glibc=$(LC_ALL=C readelf --version-info "$binary" |
        sed -n 's/.*Name: GLIBC_\([^ ]*\) .*/\1/p' | LC_ALL=C sort -V | tail -n 1)
    if [[ ! "$required_glibc" =~ ^[0-9]+(\.[0-9]+)+$ ]] ||
        ! printf '%s\n' "$required_glibc" "$glibc" | LC_ALL=C sort -VC; then
        printf 'Expected glibc %s or older, found %s.\n' "$glibc" "${required_glibc:-no version}" >&2
        exit 1
    fi

    # Pass the upstream static runtime explicitly, including with older appimagetool versions.
    runtime="$out/runtime-$arch"
    runtime_source="$runtime"
    if [[ ! -s "$runtime" ]]; then
        runtime_source="$stage/runtime"
        curl --fail --silent --show-error --location --retry 3 \
            "https://github.com/AppImage/type2-runtime/releases/download/continuous/runtime-$arch" \
            --output "$runtime_source"
    fi
    runtime_headers=$(LC_ALL=C readelf -W --program-headers "$runtime_source")
    if [[ "$runtime_headers" == *INTERP* ]]; then
        printf 'Expected a statically linked AppImage runtime.\n' >&2
        exit 1
    fi
    if [[ "$runtime_source" != "$runtime" ]]; then
        mv -f -- "$runtime_source" "$runtime"
    fi

    appdir="$stage/BTViewer.AppDir"
    desktop=usr/share/applications/btviewer.desktop
    icon=usr/share/icons/hicolor/scalable/apps/btviewer.svg
    install -Dm755 "$binary" "$appdir/usr/bin/btviewer"
    install -Dm644 packaging/btviewer.desktop "$appdir/$desktop"
    install -Dm644 packaging/btviewer.svg "$appdir/$icon"
    install -Dm644 LICENSE "$appdir/usr/share/doc/btviewer/LICENSE"
    ln -s usr/bin/btviewer "$appdir/AppRun"
    ln -s "$desktop" "$appdir/btviewer.desktop"
    ln -s "$icon" "$appdir/btviewer.svg"

    image="BT-Viewer-$arch.AppImage"
    APPIMAGE_EXTRACT_AND_RUN=1 ARCH="$arch" appimagetool --no-appstream \
        --runtime-file "$runtime" "$appdir" "$stage/$image"
    mv -f -- "$stage/$image" "$out/$image"
    printf 'Built %s (glibc %s minimum)\n' "$out/$image" "$required_glibc"
