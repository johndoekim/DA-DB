#Requires -Version 7.0
# test_child.ps1의 도우미. 다른 프로세스의 콘솔에 Ctrl+C 글쇠를 넣는다(사람이 그 창에서 누른 것과 같다).
param([int]$TargetPid)
$ErrorActionPreference = 'Stop'
Add-Type -TypeDefinition @'
using System;
using System.ComponentModel;
using System.Runtime.InteropServices;
public static class ConsoleKeys {
    [StructLayout(LayoutKind.Explicit)] struct Record {
        [FieldOffset(0)] public ushort EventType; [FieldOffset(4)] public int KeyDown; [FieldOffset(8)] public ushort Repeat;
        [FieldOffset(10)] public ushort Key; [FieldOffset(12)] public ushort Scan; [FieldOffset(14)] public char Char; [FieldOffset(16)] public uint Control;
    }
    [DllImport("kernel32.dll", SetLastError = true)] static extern bool FreeConsole();
    [DllImport("kernel32.dll", SetLastError = true)] static extern bool AttachConsole(int pid);
    [DllImport("kernel32.dll", SetLastError = true, CharSet = CharSet.Unicode)] static extern IntPtr CreateFileW(string name, uint access, uint share, IntPtr security, uint mode, uint flags, IntPtr template);
    [DllImport("kernel32.dll", SetLastError = true)] static extern bool WriteConsoleInputW(IntPtr input, Record[] records, int count, out int written);
    public static void CtrlC(int pid) {
        FreeConsole();
        if (!AttachConsole(pid)) throw new Win32Exception();
        IntPtr input = CreateFileW("CONIN$", 0xC0000000, 3, IntPtr.Zero, 3, 0, IntPtr.Zero);
        var records = new Record[2];
        for (int i = 0; i < 2; i++) records[i] = new Record { EventType = 1, KeyDown = 1 - i, Repeat = 1, Key = 0x43, Scan = 0x2E, Char = '\x03', Control = 8 };
        int written;
        if (!WriteConsoleInputW(input, records, 2, out written)) throw new Win32Exception();
    }
}
'@
[ConsoleKeys]::CtrlC($TargetPid)
