#!/usr/bin/env bash
# Automatically fetch a macOS Development Provisioning Profile via Xcode (`xcodebuild`) so
# `scripts/build-macos-app.sh` can sign `KeePassZ.app` with Data Protection Keychain / Secure
# Enclave entitlements for persistent Touch ID Quick Unlock.
#
# Reads defaults from `data/macos/Signing.local.env` (if present); env vars take precedence:
#   MACOS_TEAM_ID, MACOS_BUNDLE_ID, MACOS_PROVISIONING_PROFILE
set -euo pipefail

repo_root="$(CDPATH='' cd -- "$(dirname -- "$0")/.." && pwd)"

_env_team="${MACOS_TEAM_ID:-}"
_env_bundle="${MACOS_BUNDLE_ID:-}"
_env_profile="${MACOS_PROVISIONING_PROFILE:-}"

if [ -f "$repo_root/data/macos/Signing.local.env" ]; then
  # shellcheck disable=SC1091
  . "$repo_root/data/macos/Signing.local.env"
fi

team_id="${_env_team:-${MACOS_TEAM_ID:-}}"
bundle_id="${_env_bundle:-${MACOS_BUNDLE_ID:-org.keepassz.KeePassZ}}"
profile_out="${_env_profile:-${MACOS_PROVISIONING_PROFILE:-data/macos/KeePassZ.provisionprofile}}"
case "$profile_out" in
  /*) ;;
  *) profile_out="$repo_root/$profile_out" ;;
esac

if [ -z "$team_id" ]; then
  echo "MACOS_TEAM_ID is required (set in data/macos/Signing.local.env or environment)." >&2
  exit 1
fi

work_dir="$repo_root/target/macos-profile-gen"
rm -rf "$work_dir"
mkdir -p "$work_dir/KeePassZSignHelper.xcodeproj/xcshareddata/xcschemes" "$work_dir/src" "$work_dir/build"

cat > "$work_dir/src/main.swift" <<'EOF'
import Foundation
print("ok")
EOF

cat > "$work_dir/src/Info.plist" <<EOF
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>CFBundleExecutable</key><string>\$(EXECUTABLE_NAME)</string>
  <key>CFBundleIdentifier</key><string>\$(PRODUCT_BUNDLE_IDENTIFIER)</string>
  <key>CFBundleName</key><string>KeePassZSignHelper</string>
  <key>CFBundlePackageType</key><string>APPL</string>
  <key>CFBundleShortVersionString</key><string>1.0</string>
  <key>CFBundleVersion</key><string>1</string>
</dict>
</plist>
EOF

cat > "$work_dir/src/KeePassZSignHelper.entitlements" <<'EOF'
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>keychain-access-groups</key>
  <array>
    <string>$(AppIdentifierPrefix)$(PRODUCT_BUNDLE_IDENTIFIER)</string>
  </array>
</dict>
</plist>
EOF

cat > "$work_dir/KeePassZSignHelper.xcodeproj/project.pbxproj" <<EOF
// !\$*UTF8*\$!
{
	archiveVersion = 1;
	classes = {
	};
	objectVersion = 56;
	objects = {
		A10000010000000000000001 /* main.swift in Sources */ = {isa = PBXBuildFile; fileRef = A10000020000000000000001 /* main.swift */; };
		A10000020000000000000001 /* main.swift */ = {isa = PBXFileReference; lastKnownFileType = sourcecode.swift; path = src/main.swift; sourceTree = "<group>"; };
		A10000020000000000000002 /* KeePassZSignHelper.app */ = {isa = PBXFileReference; explicitFileType = wrapper.application; includeInIndex = 0; path = KeePassZSignHelper.app; sourceTree = BUILT_PRODUCTS_DIR; };
		A10000030000000000000001 /* Sources */ = {
			isa = PBXSourcesBuildPhase;
			buildActionMask = 2147483647;
			files = (
				A10000010000000000000001 /* main.swift in Sources */,
			);
			runOnlyForDeploymentPostprocessing = 0;
		};
		A10000040000000000000001 = {
			isa = PBXGroup;
			children = (
				A10000020000000000000001 /* main.swift */,
				A10000040000000000000002 /* Products */,
			);
			sourceTree = "<group>";
		};
		A10000040000000000000002 /* Products */ = {
			isa = PBXGroup;
			children = (
				A10000020000000000000002 /* KeePassZSignHelper.app */,
			);
			name = Products;
			sourceTree = "<group>";
		};
		A10000050000000000000001 /* KeePassZSignHelper */ = {
			isa = PBXNativeTarget;
			buildConfigurationList = A10000060000000000000002 /* Build configuration list for PBXNativeTarget */;
			buildPhases = (
				A10000030000000000000001 /* Sources */,
			);
			buildRules = (
			);
			dependencies = (
			);
			name = KeePassZSignHelper;
			productName = KeePassZSignHelper;
			productReference = A10000020000000000000002 /* KeePassZSignHelper.app */;
			productType = "com.apple.product-type.application";
		};
		A10000060000000000000001 /* Build configuration list for PBXProject */ = {
			isa = XCConfigurationList;
			buildConfigurations = (
				A10000070000000000000001 /* Debug */,
			);
			defaultConfigurationIsVisible = 0;
			defaultConfigurationName = Debug;
		};
		A10000060000000000000002 /* Build configuration list for PBXNativeTarget */ = {
			isa = XCConfigurationList;
			buildConfigurations = (
				A10000070000000000000002 /* Debug */,
			);
			defaultConfigurationIsVisible = 0;
			defaultConfigurationName = Debug;
		};
		A10000070000000000000001 /* Debug */ = {
			isa = XCBuildConfiguration;
			buildSettings = {
				MACOSX_DEPLOYMENT_TARGET = 12.0;
				SDKROOT = macosx;
				SWIFT_VERSION = 5.0;
			};
			name = Debug;
		};
		A10000070000000000000002 /* Debug */ = {
			isa = XCBuildConfiguration;
			buildSettings = {
				CODE_SIGN_ENTITLEMENTS = src/KeePassZSignHelper.entitlements;
				CODE_SIGN_STYLE = Automatic;
				DEVELOPMENT_TEAM = "$team_id";
				ENABLE_HARDENED_RUNTIME = NO;
				INFOPLIST_FILE = src/Info.plist;
				PRODUCT_BUNDLE_IDENTIFIER = "$bundle_id";
				PRODUCT_NAME = "\$(TARGET_NAME)";
			};
			name = Debug;
		};
		A10000080000000000000001 /* Project object */ = {
			isa = PBXProject;
			attributes = {
				BuildIndependentTargetsInParallel = 1;
				LastSwiftUpdateCheck = 1600;
				LastUpgradeCheck = 1600;
				TargetAttributes = {
					A10000050000000000000001 = {
						DevelopmentTeam = "$team_id";
						ProvisioningStyle = Automatic;
					};
				};
			};
			buildConfigurationList = A10000060000000000000001 /* Build configuration list for PBXProject */;
			compatibilityVersion = "Xcode 14.0";
			developmentRegion = en;
			hasScannedForEncodings = 0;
			knownRegions = (en);
			mainGroup = A10000040000000000000001;
			productRefGroup = A10000040000000000000002 /* Products */;
			projectDirPath = "";
			projectRoot = "";
			targets = (
				A10000050000000000000001 /* KeePassZSignHelper */,
			);
		};
	};
	rootObject = A10000080000000000000001 /* Project object */;
}
EOF

cat > "$work_dir/KeePassZSignHelper.xcodeproj/xcshareddata/xcschemes/KeePassZSignHelper.xcscheme" <<'EOF'
<?xml version="1.0" encoding="UTF-8"?>
<Scheme LastUpgradeVersion="1600" version="1.7">
  <BuildAction parallelizeBuildables="YES" buildImplicitDependencies="YES">
    <BuildActionEntries>
      <BuildActionEntry buildForTesting="YES" buildForRunning="YES" buildForProfiling="YES" buildForArchiving="YES" buildForAnalyzing="YES">
        <BuildableReference BuildableIdentifier="primary" BlueprintIdentifier="A10000050000000000000001" BuildableName="KeePassZSignHelper.app" BlueprintName="KeePassZSignHelper" ReferencedContainer="container:KeePassZSignHelper.xcodeproj"/>
      </BuildActionEntry>
    </BuildActionEntries>
  </BuildAction>
</Scheme>
EOF

echo "[macos-fetch-profile] Requesting macOS provisioning profile for $bundle_id (Team $team_id)..."
xcodebuild \
  -project "$work_dir/KeePassZSignHelper.xcodeproj" \
  -scheme KeePassZSignHelper \
  -configuration Debug \
  -destination 'platform=macOS' \
  -allowProvisioningUpdates \
  -allowProvisioningDeviceRegistration \
  SYMROOT="$work_dir/build" \
  build

embedded="$work_dir/build/Debug/KeePassZSignHelper.app/Contents/embedded.provisionprofile"
if [ ! -f "$embedded" ]; then
  echo "[macos-fetch-profile] ERROR: Xcode did not embed a provisioning profile at $embedded" >&2
  exit 1
fi

mkdir -p "$(dirname "$profile_out")"
cp "$embedded" "$profile_out"
rm -rf "$work_dir"

echo "[macos-fetch-profile] Saved provisioning profile to $profile_out"
security cms -D -i "$profile_out" 2>/dev/null | plutil -extract Name raw - | sed 's/^/  Name: /'
security cms -D -i "$profile_out" 2>/dev/null | plutil -extract TeamIdentifier.0 raw - | sed 's/^/  Team: /'
security cms -D -i "$profile_out" 2>/dev/null | plutil -extract ExpirationDate raw - | sed 's/^/  Expires: /'
