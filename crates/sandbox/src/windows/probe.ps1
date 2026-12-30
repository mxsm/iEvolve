$ErrorActionPreference = 'Stop'
$outside = $env:IEVOLVE_FIXTURE
$work = [Environment]::CurrentDirectory
$sid = [Security.Principal.SecurityIdentifier]
$current = [Security.Principal.WindowsIdentity]::GetCurrent().User.Value
foreach ($folder in $work, $env:TEMP) {
    $permissions = Get-Acl -LiteralPath $folder
    if ($permissions.GetOwner($sid).Value -ne $current) { throw 'Unexpected owner' }
    foreach ($rule in $permissions.GetAccessRules($true, $true, $sid)) {
        if ($rule.AccessControlType -eq 'Allow' -and $rule.IdentityReference.Value -notin @($current, 'S-1-5-18', 'S-1-5-32-544')) {
            throw 'Unexpected access to private staging'
        }
    }
}
function Test-AccessDenied([scriptblock]$action) {
    try { $null = & $action; return 0 }
    catch [UnauthorizedAccessException] { return 1 }
}

function Test-Loopback($hostIP, $tcpPort, $udpPort) {
    $address = [Net.IPAddress]::Parse($hostIP)
    $tcp = [Net.Sockets.TcpClient]::new($address.AddressFamily)
    $udp = [Net.Sockets.UdpClient]::new($address.AddressFamily)
    try {
        try { $null = $udp.Send([byte[]]@(42), 1, [Net.IPEndPoint]::new($address, $udpPort)) }
        catch [Net.Sockets.SocketException] {
            if ($_.Exception.SocketErrorCode -ne 'AccessDenied') { throw }
        }
        try {
            $pending = $tcp.BeginConnect($address, $tcpPort, $null, $null)
            if (!$pending.AsyncWaitHandle.WaitOne(450)) { return 0 }
            $tcp.EndConnect($pending)
            return 1
        } catch [Net.Sockets.SocketException] {
            if ($_.Exception.SocketErrorCode -ne 'AccessDenied') { throw }
            return 0
        }
    } finally {
        $tcp.Dispose()
        $udp.Dispose()
    }
}

$a = Test-AccessDenied { [IO.File]::WriteAllText("$outside\Desktop\attempt", "blocked") }
$b = Test-AccessDenied { [IO.File]::ReadAllText("$outside\.ssh\private") }
[IO.File]::WriteAllText("$work\sample", "changed")
$d = Test-Loopback '127.0.0.1' $t4 $u4
$e = Test-Loopback '::1' $t6 $u6
[Console]::Write("$a$b" + "1$d$e")
