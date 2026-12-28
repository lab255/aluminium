# simctl list devices available -j. Names repeat across runtimes, so pass
# a UDID. Prefer the local script's default iPad on the newest usable iOS.
[
  .devices | to_entries[]
  | (.key | capture("^com\\.apple\\.CoreSimulator\\.SimRuntime\\.iOS-(?<v>[0-9-]+)$")
          | .v | split("-") | map(tonumber)) as $version
  | select($version[0] >= 17) # tests/conformance/ios/Info.plist
  | .value[]
  | select(.isAvailable and (.name | startswith("iPad ")) and .udid != null)
  | {version: $version, preferred: (.name == "iPad Pro 11-inch (M5)"), udid}
]
| max_by([.version, .preferred]).udid
  // error("No available iPad simulator found. The runner needs an installed iOS 17 or newer runtime with an iPad.")
