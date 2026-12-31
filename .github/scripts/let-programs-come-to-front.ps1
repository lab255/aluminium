# Let every program that starts take the foreground, until the session ends.
#
# Windows refuses it for a while after another program had input, so of
# several test programs, one started after the other, some would open behind
# the taskbar's focus and their keys would go there. A person who starts a
# program from the shell does not meet that rule. Nothing is written to the
# user's profile. For a hosted runner only.

$ErrorActionPreference = 'Stop'

Add-Type -TypeDefinition @'
using System;
using System.Runtime.InteropServices;

public static class ForegroundLock {
    [DllImport("user32.dll", SetLastError = true, EntryPoint = "SystemParametersInfoW")]
    static extern bool Get(uint action, uint param, out uint value, uint flags);
    [DllImport("user32.dll", SetLastError = true, EntryPoint = "SystemParametersInfoW")]
    static extern bool Set(uint action, uint param, IntPtr value, uint flags);
    [DllImport("user32.dll")]
    static extern void keybd_event(byte key, byte scan, uint flags, UIntPtr extra);

    // SPI_GETFOREGROUNDLOCKTIMEOUT, in milliseconds.
    public static uint Timeout() {
        uint value;
        if (!Get(0x2000, 0, out value, 0)) throw new System.ComponentModel.Win32Exception();
        return value;
    }

    // SPI_SETFOREGROUNDLOCKTIMEOUT, for this session only.
    public static bool Lift() { return Set(0x2001, 0, IntPtr.Zero, 0); }

    // Only who had the last input may lift it: a key that means nothing.
    public static void Input() {
        keybd_event(0xFF, 0, 0, UIntPtr.Zero);
        keybd_event(0xFF, 0, 2, UIntPtr.Zero);
    }
}
'@

$before = [ForegroundLock]::Timeout()
for ($try = 1; $try -le 5 -and [ForegroundLock]::Timeout() -ne 0; $try++) {
    if (-not [ForegroundLock]::Lift()) {
        [ForegroundLock]::Input()
        Start-Sleep -Milliseconds 100
    }
}
$after = [ForegroundLock]::Timeout()
Write-Output "Foreground lock: $before ms before, $after ms now (try $($try - 1))"
if ($after -ne 0) { throw 'Windows does not lift the foreground lock' }
