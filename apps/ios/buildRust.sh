#!/bin/sh
# Xcode 构建阶段。工具链与团队签名均由当前开发环境提供。
set -eu
export PATH="${CARGO_HOME:-$HOME/.cargo}/bin:$PATH"
root=$(cd "$SRCROOT/../.." && pwd)
cd "$root"
case "$PLATFORM_NAME" in
  iphoneos) target=aarch64-apple-ios; clangTarget=arm64-apple-ios$IPHONEOS_DEPLOYMENT_TARGET ;;
  iphonesimulator) target=aarch64-apple-ios-sim; clangTarget=arm64-apple-ios$IPHONEOS_DEPLOYMENT_TARGET-simulator ;;
  *) echo "error: 仅支持 iOS 真机与 Apple 芯片模拟器"; exit 1 ;;
esac
profile=debug
set --
if [ "$CONFIGURATION" = Release ]; then
  profile=release
  set -- --release
fi
export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$root/target}"
export CARGO_PROFILE_DEV_DEBUG=0 CARGO_PROFILE_DEV_INCREMENTAL=false
export LIBCLANG_PATH="$DEVELOPER_DIR/Toolchains/XcodeDefault.xctoolchain/usr/lib"
targetVar=$(printf '%s' "$target" | tr '-' '_')
export "BINDGEN_EXTRA_CLANG_ARGS_${targetVar}=-isysroot \"$SDKROOT\" -target $clangTarget"
# Cargo 的宿主构建依赖使用 Mac SDK，目标 SDK 由目标三元组和以上 bindgen 参数决定。
unset SDKROOT CC CXX CFLAGS CXXFLAGS LDFLAGS SWIFT_EXEC
cargo build --locked --lib -p coda-ios --target "$target" "$@"
mkdir -p "$DERIVED_FILE_DIR"
ln -sf "$CARGO_TARGET_DIR/$target/$profile/libcoda_ios.a" "$DERIVED_FILE_DIR/libcoda_ios.a"
version="${appVersion:-$(plutil -extract version raw -o - package.json)}"
if ! printf '%s\n' "$version" | grep -Eq '^[0-9]+\.[0-9]+\.[0-9]+(-(dev|alpha|beta|rc)\.[1-9][0-9]{0,2})?$'; then
  echo "error: 应用版本无效或预发布序号超过 999"
  exit 1
fi
marketing=${version%%-*}
buildNumber=$(printf '%s' "$version" | awk -F '[.-]' '{ stage=4; if ($4=="dev") stage=0; if ($4=="alpha") stage=1; if ($4=="beta") stage=2; if ($4=="rc") stage=3; printf "%.0f", $1*100000000+$2*1000000+$3*10000+stage*1000+$5 }')
info="$DERIVED_FILE_DIR/codaInfo.plist"
cp "$SRCROOT/info.plist" "$info"
plutil -replace CFBundleShortVersionString -string "$marketing" "$info"
plutil -replace CFBundleVersion -string "$buildNumber" "$info"
plutil -insert codaVersion -string "$version" "$info"
