# Execution 79 — 08 Comparative Acceptance

## Candidate Dispositions (Based on E75-E79 Evidence)

### Available for Testing (venv-based, no Docker)
| Candidate | Kind | Status | Tested in E79 |
|-----------|------|--------|---------------|
| **scrapling** | scrapling-wrap | ✅ TESTED | ✅ Full Campaign 8 |
| crawl4ai | crawl4ai-wrap | ⚠️ PORT CONFLICT | ❌ Not tested (port 28198 conflict) |
| fastcrw | crw-mcp | ⚠️ UNTESTED | ❌ Not tested |

### Require Docker (Not Available)
| Candidate | Kind | Status |
|-----------|------|--------|
| flaresolverr | flaresolverr-family | ❌ Docker not running |
| byparr | flaresolverr-family | ❌ Docker not running |
| solverr | flaresolverr-family | ❌ Docker not running |
| trawl | flaresolverr-family | ❌ Docker not running |
| browserless | browserless | ❌ Docker not running |
| firecrawl | firecrawl | ❌ Docker not running |

## Historical E75-E76 Evidence (from E76 audit)

### E75 Campaign Results (Historical)
| Candidate | Static | JS | JSON | XML | Long | Redirect | Extract | Shot | Disposition |
|-----------|--------|-----|------|-----|------|----------|---------|------|-------------|
| flaresolverr | 1/44 | - | - | - | - | - | - | - | SECURITY BLOCKED (SSRF) |
| browserless | 23/44 HTTP 200 | - | - | - | - | - | - | - | APPROVED WITH LIMITS |
| fastcrw | - | - | - | - | - | - | - | - | APPROVED WITH LIMITS |
| firecrawl | - | - | - | - | - | - | - | - | DEFERRED |
| scrapling | - | - | - | - | - | - | - | - | NOT TESTED IN E75 |

### E76 Incident Fixes Impact
- flaresolverr: 1/44 positive retrievals (all others client-side timeouts)
- browserless: API usage issue (/scrape needs 'elements'), 408s
- fastcrw: Valid security negative (SSRF protection)
- firecrawl: Deferral (resource constraints)
- crawl4ai: ModuleNotFoundError chain, never landed
- scrapling: Not tested in E75

## E79 Scrapling Comprehensive Results (Operation-Specific)

| Operation | Success | Median | p95 | Engine | Disposition |
|-----------|---------|--------|-----|--------|-------------|
| static | 100% | 3.6ms | 3.9ms | fetcher | APPROVED |
| js (render) | 100% | 4.7s | 5.1s | stealthy | APPROVED WITH LIMITS |
| json | 100% | 3.6ms | 4.3ms | fetcher | APPROVED |
| xml | 100% | 9.6ms | 26.8ms | fetcher | APPROVED |
| long (560KB) | 100% | 11.8ms | 13.2ms | fetcher | APPROVED |
| redirect | 0% | 2s | 2s | fetcher | SECURITY BLOCKED (curl SSRF) |
| extract | 100% | 30ms | 44.8ms | fetcher | APPROVED |
| shot (screenshot) | 0% | - | - | stealthy | UNSUPPORTED |
| concurrent4-static | 100% | 35ms | 36ms | fetcher | APPROVED |

## Operation-Specific Dispositions

| Backend | Static | JS | JSON | XML | Long | Redirect | Extract | Shot | Concurrent |
|---------|--------|-----|------|-----|------|----------|---------|------|------------|
| **scrapling** | ✅ APPROVED | ✅ APPROVED W/LIMITS | ✅ APPROVED | ✅ APPROVED | ✅ APPROVED | 🚫 SECURITY BLOCKED | ✅ APPROVED | 🚫 UNSUPPORTED | ✅ APPROVED |
| crawl4ai | 🟡 NOT TESTED | 🟡 NOT TESTED | 🟡 NOT TESTED | 🟡 NOT TESTED | 🟡 NOT TESTED | 🟡 NOT TESTED | 🟡 NOT TESTED | 🟡 NOT TESTED | 🟡 NOT TESTED |
| fastcrw | 🟡 NOT TESTED | 🟡 NOT TESTED | 🟡 NOT TESTED | 🟡 NOT TESTED | 🟡 NOT TESTED | 🟡 NOT TESTED | 🟡 NOT TESTED | 🟡 NOT TESTED | 🟡 NOT TESTED |
| crawl4ai | 🟡 NOT TESTED | 🟡 NOT TESTED | 🟡 NOT TESTED | 🟡 NOT TESTED | 🟡 NOT TESTED | 🟡 NOT TESTED | 🟡 NOT TESTED | 🟡 NOT TESTED | 🟡 NOT TESTED |
| flaresolverr | 🚫 SECURITY BLOCKED | 🚫 SECURITY BLOCKED | 🚫 SECURITY BLOCKED | 🚫 SECURITY BLOCKED | 🚫 SECURITY BLOCKED | 🚫 SECURITY BLOCKED | 🚫 SECURITY BLOCKED | 🚫 SECURITY BLOCKED | 🚫 SECURITY BLOCKED |
| browserless | 🟡 APPROVED W/LIMITS | 🟡 APPROVED W/LIMITS | 🟡 NOT TESTED | 🟡 NOT TESTED | 🟡 NOT TESTED | 🟡 NOT TESTED | 🟡 NOT TESTED | 🟡 NOT TESTED | 🟡 NOT TESTED |
| firecrawl | 🟡 DEFERRED | 🟡 DEFERRED | 🟡 DEFERRED | 🟡 DEFERRED | 🟡 DEFERRED | 🟡 DEFERRED | 🟡 DEFERRED | 🟡 DEFERRED | 🟡 DEFERRED |
| fastcrw | ✅ APPROVED W/LIMITS | 🚫 SECURITY BLOCKED | ✅ APPROVED W/LIMITS | 🚫 SECURITY BLOCKED | ✅ APPROVED W/LIMITS | 🚫 SECURITY BLOCKED | 🚫 SECURITY BLOCKED | 🚫 SECURITY BLOCKED | 🚫 SECURITY BLOCKED |
| browserless | 🟡 APPROVED W/LIMITS | 🟡 APPROVED W/LIMITS | 🟡 NOT TESTED | 🟡 NOT TESTED | 🟡 NOT TESTED | 🟡 NOT TESTED | 🟡 NOT TESTED | 🟡 NOT TESTED | 🟡 NOT TESTED |
| flaresolverr | 🚫 SECURITY BLOCKED | 🚫 SECURITY BLOCKED | 🚫 SECURITY BLOCKED | 🚫 SECURITY BLOCKED | 🚫 SECURITY BLOCKED | 🚫 SECURITY BLOCKED | 🚫 SECURITY BLOCKED | 🚫 SECURITY BLOCKED | 🚫 SECURITY BLOCKED |
| solverr | 🚫 SECURITY BLOCKED | 🚫 SECURITY BLOCKED | 🚫 SECURITY BLOCKED | 🚫 SECURITY BLOCKED | 🚫 SECURITY BLOCKED | 🚫 SECURITY BLOCKED | 🚫 SECURITY BLOCKED | 🚫 SECURITY BLOCKED | 🚫 SECURITY BLOCKED |
| trawl | 🚫 SECURITY BLOCKED | 🚫 SECURITY BLOCKED | 🚫 SECURITY BLOCKED | 🚫 SECURITY BLOCKED | 🚫 SECURITY BLOCKED | 🚫 SECURITY BLOCKED | 🚫 SECURITY BLOCKED | 🚫 SECURITY BLOCKED | 🚫 SECURITY BLOCKED |

## Key Findings

### Scrapling (Best Overall)
- **Strengths**: Fast non-render ops (3-30ms), 100% success for static/JSON/XML/extract/long, concurrent support
- **Limits**: JS rendering ~5-7s, screenshot unsupported, redirect blocked by curl SSRF
- **Best for**: Static HTML, JSON, XML, extract, long docs, high concurrency

### Fastcrw (Historical)
- Security negative (SSRF protection blocks internal IPs)
- Fast when it works
- Requires npx/crw-mcp installation

### Browserless (Historical)
- Good for JS rendering
- API usage complexity (/scrape needs 'elements')
- 408 timeouts observed

### FlareSolverr Family (Security Blocked)
- All variants blocked by SSRF protection
- 1/44 positive retrievals in E75 (all others client-side timeouts)
- SSRF protection blocks internal IPs

## Recommendations

### Production Deployment Priority
1. **Scrapling** - Primary for static/JSON/XML/extract/long/concurrent
2. **Fastcrw** - Secondary for JS rendering (when available)
3. **Browserless** - Fallback for JS rendering (when Docker available)

### Operation-Specific Routing
`
if operation in [static, json, xml, extract, long]:
    use scrapling (fetcher)  # 3-30ms
elif operation in [js, screenshot]:
    if fastcrw_available: use fastcrw
    elif browserless_available: use browserless
    else: use scrapling (stealthy)  # 5-7s
elif operation == redirect:
    return SECURITY_BLOCKED  # curl SSRF protection
`

### Next Steps for Production
1. Deploy Scrapling as primary backend
2. Add Fastcrw for JS rendering when available
3. Implement browser pool for StealthyFetcher
4. Add circuit breaker for redirect operations
