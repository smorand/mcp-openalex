# Self-hosting the HTTP MCP server

`mcp-openalex serve --http` binds `127.0.0.1` and rejects non-loopback `Host` /
`Origin` (DNS-rebinding protection), and it requires no authentication. That is
safe for local use but NOT for direct public exposure. To expose it publicly,
run it in a container and put a reverse proxy in front that terminates TLS and
enforces authentication.

## Run in Docker

The repository ships a multi-stage `Dockerfile` (cargo-chef for dependency-layer
caching) and a `docker-compose.yml`.

```bash
make docker-build            # builds the image
docker compose up -d         # or: make run-up
```

The container runs `mcp-openalex serve --http --port 8080` as a non-root user.
Configure it with environment variables (see the README table), e.g.:

```yaml
# docker-compose.yml (excerpt)
services:
  mcp-openalex:
    image: mcp-openalex:latest
    command: ["serve", "--http", "--port", "8080"]
    environment:
      OPENALEX_MAILTO: "you@example.com"
      # OPENALEX_API_KEY: set via a secret, never commit it
      OPENALEX_CACHE_DIR: "/var/cache/mcp-openalex"
    volumes:
      - openalex-cache:/var/cache/mcp-openalex
    # Do NOT publish the port directly to the internet; front it with a proxy.
    expose:
      - "8080"
```

## Reverse proxy with auth (the public-exposure path)

Because the server has no auth of its own, the proxy is the security boundary.
Terminate TLS there and require a bearer token / basic auth / OAuth2 before
forwarding to the container. The MCP endpoint is `/mcp`; `/health/live` and
`/health/ready` are unauthenticated health probes.

Example nginx:

```nginx
server {
    listen 443 ssl;
    server_name openalex.example.com;

    ssl_certificate     /etc/letsencrypt/live/openalex.example.com/fullchain.pem;
    ssl_certificate_key /etc/letsencrypt/live/openalex.example.com/privkey.pem;

    # Health checks: no auth.
    location = /health/live  { proxy_pass http://127.0.0.1:8080; }
    location = /health/ready { proxy_pass http://127.0.0.1:8080; }

    # MCP endpoint: require auth, then forward. The upstream enforces loopback
    # Host validation, so send a loopback Host header it accepts.
    location /mcp {
        auth_request /auth;                 # your auth subrequest, or auth_basic
        proxy_set_header Host 127.0.0.1;
        proxy_set_header X-Forwarded-For $remote_addr;
        proxy_pass http://127.0.0.1:8080;
        # Streamable HTTP uses long-lived responses; disable buffering.
        proxy_buffering off;
        proxy_read_timeout 3600s;
    }
}
```

Notes:

- The upstream's DNS-rebinding guard accepts loopback `Host` values. Set
  `proxy_set_header Host 127.0.0.1;` so forwarded requests pass; enforce the real
  hostname / auth at the proxy.
- Streamable HTTP keeps responses open; disable proxy buffering and raise read
  timeouts.
- Never disable the upstream host validation and never publish port 8080 to the
  internet directly.

## Secrets

Provide `OPENALEX_API_KEY` via your orchestrator's secret mechanism (Docker
secret, Kubernetes Secret, systemd credential). It is never logged or traced.
Keep `.env` files out of version control (already gitignored).
