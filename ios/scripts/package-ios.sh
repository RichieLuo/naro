#!/bin/sh
set -eu

if [ "$#" -gt 1 ]; then
    printf 'Usage: %s [BUILD_NUMBER]\n' "$0" >&2
    exit 2
fi
if [ "$#" -eq 1 ]; then
    case "$1" in
        ''|*[!0-9]*)
            printf 'BUILD_NUMBER must be a positive integer.\n' >&2
            exit 2
            ;;
    esac
    if [ "$1" -eq 0 ]; then
        printf 'BUILD_NUMBER must be a positive integer.\n' >&2
        exit 2
    fi
    set -- "CURRENT_PROJECT_VERSION=$1"
fi

ios_dir=$(CDPATH= cd -- "$(dirname -- "$0")/.." && pwd)
packages="$ios_dir/build/packages"
mkdir -p "$packages"
staging=$(mktemp -d "$ios_dir/build/.package.XXXXXX")
trap 'rm -rf "$staging"' EXIT
trap 'exit 130' INT
trap 'exit 143' TERM

xcodebuild -project "$ios_dir/Naro.xcodeproj" -scheme Naro -configuration Release \
    -destination 'generic/platform=iOS' -derivedDataPath "$staging/DerivedData" \
    CODE_SIGNING_ALLOWED=NO CODE_SIGNING_REQUIRED=NO "$@" build >&2

app="$staging/DerivedData/Build/Products/Release-iphoneos/Naro.app"
version=$(plutil -extract CFBundleShortVersionString raw -o - "$app/Info.plist")
build=$(plutil -extract CFBundleVersion raw -o - "$app/Info.plist")
mkdir "$staging/Payload"
mv "$app" "$staging/Payload/Naro.app"
ditto -c -k --norsrc --keepParent "$staging/Payload" "$staging/Naro.ipa"

output=$(mktemp -d "$packages/naro.XXXXXX")
timestamp=$(date +%Y%m%d%H%M%S)
ipa="$output/Naro-$version-$build-unsigned-$timestamp.ipa"
mv "$staging/Naro.ipa" "$ipa"
printf 'IPA: %s\n' "$ipa" >&2

publish-ipa naro "$ipa"
