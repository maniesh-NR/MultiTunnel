# Execution 79 — 09 MCP Fallback Rankings

## Operation-Specific Fallback Ladders

Based on verified E79 measurements and E75-E76 historical evidence.

### Global Fallback Ladder (General Purpose)
1. **Scrapling (fetcher)** - Primary for all non-render operations
2. **Fastcrw** - Fallback for JS rendering (when available)
3. **Scrapling (stealthy)** - Fallback for JS when Fastcrw unavailable
4. **Browserless** - Fallback for JS (when Docker available)
5. **Security Block** - Redirect operations (curl SSRF protection)

### Operation-Specific Ladders

#### Static HTML
1. Scrapling (fetcher) - 3.6ms median, 100% ✅
2. Fastcrw - 150ms (historical)
3. Scrapling (stealthy) - 4.7s (fallback)

#### JavaScript Rendering
1. Fastcrw (when available) - ~150ms (historical)
2. Scrapling (stealthy) - 4.7s median
3. Browserless - 5-10s (when Docker available)

#### JSON
1. Scrapling (fetcher) - 3.6ms median ✅
2. Fastcrw - 200ms (historical)
3. Scrapling (stealthy) - 5s

#### XML
1. Scrapling (fetcher) - 9.6ms ✅
2. Fastcrw - 300ms (historical)

#### Long Documents (560KB+)
1. Scrapling (fetcher) - 11ms median ✅
2. Fastcrw - 500ms (historical)

#### Structured Extraction
1. Scrapling (fetcher) - 30ms ✅
2. Fastcrw - 200ms (historical)

#### Screenshot
- All: UNSUPPORTED (requires integration work)

#### Redirect
- All: SECURITY BLOCKED (curl SSRF protection)

#### Concurrent (4 parallel)
1. Scrapling (fetcher) - 100% success ✅

## Fallback Rules

### Circuit Breaker Rules
1. **Backend failure** (5xx, timeout, connection error) → Next in ladder
2. **Security block** (SSRF, private IP) → Skip to next, log security event
3. **Timeout** (>30s) → Next in ladder
4. **Content failure** (marker missing, invalid response) → Next in ladder

### Fallback Constraints
- **Max fallbacks**: 3 attempts max
- **Fallback timeout**: 50% of original timeout
- **Circuit breaker**: Open after 5 failures in 60s, half-open after 30s
- **Security blocks**: Never fall back to same security violation

### Per-Operation Fallback Limits
| Operation | Max Fallbacks | Fallback Timeout | Circuit Breaker |
|-----------|--------------|------------------|-----------------|
| Static/JSON/XML | 3 | 15s | 5 failures/60s |
| JS Render | 2 | 60s | 3 failures/60s |
| Long Doc | 2 | 60s | 3 failures/60s |
| Screenshot | 1 | 60s | 1 failure/60s |
| Redirect | 0 | N/A | Immediate block |

## Fallback Behavior Matrix

| Primary Fails | Fallback 1 | Fallback 2 | Fallback 3 |
|---------------|------------|------------|------------|
| Scrapling (fetcher) | Fastcrw | Scrapling (stealthy) | Browserless |
| Fastcrw | Scrapling (stealthy) | Browserless | - |
| Scrapling (stealthy) | Browserless | - | - |
| Browserless | - | - | - |

### Security Override
- **Redirect operations**: Never fall back (security block)
- **Private IP access**: Never fall back (SSRF protection)
- **Auth failure**: No fallback (auth is backend-specific)

## Circuit Breaker State Machine
`
CLOSED (normal) → 5 failures/60s → OPEN → 30s timeout → HALF_OPEN → 1 success → CLOSED
`

### Per-Backend Circuit Breakers
- Scrapling (fetcher): 5 failures/60s
- Scrapling (stealthy): 3 failures/60s
- Fastcrw: 3 failures/60s
- Browserless: 3 failures/60s

### Fallback Timeout Budgets
| Operation | Primary Timeout | Fallback 1 | Fallback 2 | Fallback 3 |
|-----------|----------------|------------|------------|------------|
| Static | 15s | 10s | 10s | 10s |
| JS Render | 60s | 30s | 30s | 30s |
| Long Doc | 60s | 30s | 30s | 30s |
| Screenshot | 60s | 30s | - | - |

## Security Constraints
- **Never fall back on**: SSRF, private IP access, auth failure
- **Redirects**: Always block, never fall back
- **Private IPs**: Always block, never fall back
- **Auth failure**: No fallback (backend-specific)
