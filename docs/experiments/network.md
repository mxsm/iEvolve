# Sandboxed network access

## Network trial on the WSL2 fallback

The sandbox from #38 had a private network namespace with only loopback. A temporary HTTP adapter inside it passed requests over a dedicated pipe to an ordinary host process. The host accepted a single pinned package URL, constructed its own HTTPS GET and verified TLS. It accepted no arbitrary tunnels, request headers or redirects.

| Check | Observation |
| --- | --- |
| No proxy | The private proxy port refused connections. The registry IP and a documentation IP were unreachable on 443 and 8443. |
| Proxy running | Direct connections to the registry IP still had no route. A second loopback port refused connections. |
| Disallowed requests | IP literal, alternate port, another domain, misleading suffix and user-info URL all returned 403. |
| Allowed request | The sandbox received the is-number 7.0.0 npm archive and verified its SHA-512 integrity against the published digest. |
| System proxy upstream | Repeating the trial with an HTTPS tunnel through the system proxy gave the same five denials and one verified download. |
| Broker stopped | The adapter returned 502. Direct access still failed. |

**Browser access.** A server on private loopback answered an internal control request. Windows Edge in headless mode could not reach it directly. The server recorded zero direct hits and a separate TCP probe got connection refused. With an explicit host relay bound to loopback and restricted to one random route, Edge rendered the server's unique response. Exactly one request reached the server. Another path returned 404 and triggered no additional request.

**Decision.** For WSL2, keep the network namespace isolated and put the permission decision in the host process behind a per-command pipe. Forward development services only by explicit opt-in. This trial covered a single artifact fetch. General HTTPS tunnelling remains untested. Keep networking disabled by default and require approval per command where filtering is unproven. Defer external-agent access on such backends.

**Pending.** The native MXC run is blocked by the startup failure in #38. The [MXC proxy deployment requirements](https://github.com/microsoft/mxc/blob/main/docs/backends/process-container/networking.md#proxy-identity-and-firewall-authorization) include an identity and firewall authorization for an AppContainer. No profile, package or firewall rule was installed. AppContainer behavior remains unverified. Do not use an ordinary loopback listener as an identity-checked MXC proxy.
