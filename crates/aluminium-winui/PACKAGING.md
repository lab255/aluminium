# The runtime beside the program: notes for the packaging phase

Windows App SDK 2.7.2, compared with what MSBuild makes of Microsoft's own
self-contained, unpackaged sample (`WindowsAppSDK-Samples` at `a2ad205a`,
`SelfContainedDeployment`, x64 and arm64).

## The file with XAML's styles

`resources.pri`, beside the program. It is an index with the compiled styles,
texts and pictures of XAML in it. The parts beside the program are not read by
themselves: it has to be one file, `resources.pri` or, as MSBuild has it,
`<program>.pri`. WinUI does not start without it. MSBuild makes it with
`makepri.exe` of the Windows SDK, from a part of each package. We take the one
of Microsoft's shared runtime as it is: it has the same three parts
(`Microsoft.UI.pri`, `Microsoft.UI.Xaml.Controls.pri`,
`Microsoft.WindowsAppRuntime.pri`) in it. One file per version of the SDK is
enough, as long as the program has no resources of its own in that form.

## How `stage` differs from MSBuild

- The same: every file the stage has, byte for byte, but for the signature of
  `Microsoft.Internal.FrameworkUdk.dll`.
- MSBuild's `<program>.pri` also has the program's own XAML. Ours is
  `resources.pri` of the shared runtime.
- The manifest: MSBuild embeds 1,031 classes, ours has 944. The others are
  of packages this proof does not take (AI, machine learning and the like).
- MSBuild's manifest also has six proxy stubs for calls between processes and
  apartments; ours has none. The proof never needed one.
- Languages: `stage <folder> x64 en-us` leaves out the texts of the others.
- The licences are put beside the files; MSBuild does not do that.
- Not in ours: .NET's own files, and those of the packages named above, with
  `DWriteCore.dll` and `DirectML.dll`.

## The manifest

The program needs one manifest with both the runtime's classes and what the app
has already (the common controls version 6, the scaling). Two embedded
manifests do not add up: `mt.exe` has to merge them. Without the common
controls a program that uses a task dialog does not start.
