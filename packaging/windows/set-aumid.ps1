<#
.SYNOPSIS
    Create a Windows shortcut and stamp it with an AppUserModelID.

.DESCRIPTION
    Unpackaged desktop apps need a Start Menu shortcut carrying
    System.AppUserModel.ID before Windows shows their toasts. NSIS can create
    the .lnk, but its CreateShortCut instruction cannot write that property,
    so the installer calls this script afterwards.

    `host/src/notify.rs` passes the same AUMID to the toast API.

.PARAMETER ShortcutPath
    Full path of the .lnk to create or replace.

.PARAMETER TargetPath
    Full path of wandpad.exe.

.PARAMETER Aumid
    The AppUserModelID, "dev.wandpad.Host".

.PARAMETER IconPath
    Optional .ico used for the shortcut icon.

.PARAMETER Arguments
    Optional command line. Empty for the Start Menu shortcut.

.PARAMETER WorkingDirectory
    Optional working directory. Defaults to the target's directory.

.PARAMETER Description
    Optional shortcut comment.
#>

[CmdletBinding()]
param(
    [Parameter(Mandatory = $true)][string]$ShortcutPath,
    [Parameter(Mandatory = $true)][string]$TargetPath,
    [Parameter(Mandatory = $true)][string]$Aumid,
    [string]$IconPath = "",
    [string]$Arguments = "",
    [string]$WorkingDirectory = "",
    [string]$Description = "Wandpad Host"
)

$ErrorActionPreference = "Stop"

$source = @"
using System;
using System.Runtime.InteropServices;

namespace Wandpad
{
    [ComImport, Guid("00021401-0000-0000-C000-000000000046")]
    internal class ShellLink
    {
    }

    [ComImport, InterfaceType(ComInterfaceType.InterfaceIsIUnknown),
     Guid("000214F9-0000-0000-C000-000000000046")]
    internal interface IShellLinkW
    {
        void GetPath([Out, MarshalAs(UnmanagedType.LPWStr)] System.Text.StringBuilder pszFile,
                     int cch, IntPtr pfd, uint fFlags);
        void GetIDList(out IntPtr ppidl);
        void SetIDList(IntPtr pidl);
        void GetDescription([Out, MarshalAs(UnmanagedType.LPWStr)] System.Text.StringBuilder pszName,
                            int cch);
        void SetDescription([MarshalAs(UnmanagedType.LPWStr)] string pszName);
        void GetWorkingDirectory([Out, MarshalAs(UnmanagedType.LPWStr)] System.Text.StringBuilder pszDir,
                                 int cch);
        void SetWorkingDirectory([MarshalAs(UnmanagedType.LPWStr)] string pszDir);
        void GetArguments([Out, MarshalAs(UnmanagedType.LPWStr)] System.Text.StringBuilder pszArgs,
                          int cch);
        void SetArguments([MarshalAs(UnmanagedType.LPWStr)] string pszArgs);
        void GetHotkey(out short pwHotkey);
        void SetHotkey(short wHotkey);
        void GetShowCmd(out int piShowCmd);
        void SetShowCmd(int iShowCmd);
        void GetIconLocation([Out, MarshalAs(UnmanagedType.LPWStr)] System.Text.StringBuilder pszIconPath,
                             int cch, out int piIcon);
        void SetIconLocation([MarshalAs(UnmanagedType.LPWStr)] string pszIconPath, int iIcon);
        void SetRelativePath([MarshalAs(UnmanagedType.LPWStr)] string pszPathRel, uint dwReserved);
        void Resolve(IntPtr hwnd, uint fFlags);
        void SetPath([MarshalAs(UnmanagedType.LPWStr)] string pszFile);
    }

    [ComImport, InterfaceType(ComInterfaceType.InterfaceIsIUnknown),
     Guid("0000010b-0000-0000-C000-000000000046")]
    internal interface IPersistFile
    {
        void GetClassID(out Guid pClassID);
        [PreserveSig] int IsDirty();
        void Load([MarshalAs(UnmanagedType.LPWStr)] string pszFileName, uint dwMode);
        void Save([MarshalAs(UnmanagedType.LPWStr)] string pszFileName,
                  [MarshalAs(UnmanagedType.Bool)] bool fRemember);
        void SaveCompleted([MarshalAs(UnmanagedType.LPWStr)] string pszFileName);
        void GetCurFile([MarshalAs(UnmanagedType.LPWStr)] out string ppszFileName);
    }

    [ComImport, InterfaceType(ComInterfaceType.InterfaceIsIUnknown),
     Guid("886D8EEB-8CF2-4446-8D02-CDBA1DBDCF99")]
    internal interface IPropertyStore
    {
        void GetCount(out uint cProps);
        void GetAt(uint iProp, out PROPERTYKEY pkey);
        void GetValue(ref PROPERTYKEY key, out PROPVARIANT pv);
        void SetValue(ref PROPERTYKEY key, ref PROPVARIANT pv);
        void Commit();
    }

    [StructLayout(LayoutKind.Sequential)]
    internal struct PROPERTYKEY
    {
        public Guid fmtid;
        public uint pid;
    }

    [StructLayout(LayoutKind.Sequential)]
    internal struct PROPVARIANT
    {
        public ushort vt;
        public ushort wReserved1;
        public ushort wReserved2;
        public ushort wReserved3;
        public IntPtr pointerValue;
        public IntPtr padding;
    }

    public static class Aumid
    {
        private const ushort VT_LPWSTR = 31;
        private static readonly Guid AppUserModelIdFormat =
            new Guid("9F4C2855-9F79-4B39-A8D0-E1D42DE1D5F3");

        [DllImport("ole32.dll")]
        private static extern int PropVariantClear(ref PROPVARIANT pvar);

        public static void Create(
            string shortcutPath,
            string targetPath,
            string aumid,
            string iconPath,
            string arguments,
            string workingDirectory,
            string description)
        {
            if (String.IsNullOrEmpty(shortcutPath))
                throw new ArgumentException("shortcutPath");
            if (String.IsNullOrEmpty(targetPath))
                throw new ArgumentException("targetPath");
            if (String.IsNullOrEmpty(aumid))
                throw new ArgumentException("aumid");

            IShellLinkW link = (IShellLinkW)new ShellLink();
            link.SetPath(targetPath);
            if (!String.IsNullOrEmpty(arguments))
                link.SetArguments(arguments);
            if (!String.IsNullOrEmpty(workingDirectory))
                link.SetWorkingDirectory(workingDirectory);
            if (!String.IsNullOrEmpty(iconPath))
                link.SetIconLocation(iconPath, 0);
            if (!String.IsNullOrEmpty(description))
                link.SetDescription(description);
            link.SetShowCmd(1 /* SW_SHOWNORMAL */);

            PROPERTYKEY key = new PROPERTYKEY();
            key.fmtid = AppUserModelIdFormat;
            key.pid = 5; // PKEY_AppUserModel_ID

            PROPVARIANT value = new PROPVARIANT();
            value.vt = VT_LPWSTR;
            value.pointerValue = Marshal.StringToCoTaskMemUni(aumid);
            try
            {
                IPropertyStore store = (IPropertyStore)link;
                store.SetValue(ref key, ref value);
                store.Commit();
            }
            finally
            {
                PropVariantClear(ref value);
            }

            ((IPersistFile)link).Save(shortcutPath, true);
        }
    }
}
"@

try {
    if (-not (Test-Path -LiteralPath $TargetPath)) {
        throw "The shortcut target does not exist: $TargetPath"
    }

    $parent = Split-Path -Parent $ShortcutPath
    if ($parent -and -not (Test-Path -LiteralPath $parent)) {
        New-Item -ItemType Directory -Force -Path $parent | Out-Null
    }

    Add-Type -TypeDefinition $source -Language CSharp

    [Wandpad.Aumid]::Create(
        $ShortcutPath,
        $TargetPath,
        $Aumid,
        $IconPath,
        $Arguments,
        $WorkingDirectory,
        $Description
    )
} catch {
    Write-Error "Could not set the AppUserModelID on $ShortcutPath: $_"
    exit 1
}
