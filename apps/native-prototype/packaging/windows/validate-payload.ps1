function Assert-X64Gui([string]$Path) {
    $reader = [IO.BinaryReader]::new([IO.File]::OpenRead($Path))
    try {
        if ($reader.ReadUInt16() -ne 0x5a4d) { throw 'The payload is not a Windows PE.' }
        $reader.BaseStream.Position = 60
        $header = $reader.ReadUInt32()
        if ($header + 94 -gt $reader.BaseStream.Length) { throw 'The PE header is truncated.' }
        $reader.BaseStream.Position = $header
        if ($reader.ReadUInt32() -ne 0x4550 -or $reader.ReadUInt16() -ne 0x8664) {
            throw 'The payload must be an x64 executable.'
        }
        $reader.BaseStream.Position = $header + 24
        if ($reader.ReadUInt16() -ne 0x20b) { throw 'The payload must use a 64-bit PE header.' }
        $reader.BaseStream.Position = $header + 92
        if ($reader.ReadUInt16() -ne 2) { throw 'The payload must be a Windows GUI executable.' }
    } finally {
        $reader.Dispose()
    }
}
