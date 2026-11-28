# Dashboard (web)

Next.js 16 + Tailwind v4 + shadcn/ui (Base UI) + Recharts dashboard that reads the Neon database directly over Neon's HTTP serverless driver — no API functions, no pooled TCP connections.

## Run locally

```bash
cp ../.env .env.local      # for the DATABASE_URL var (or paste one)
pnpm install
pnpm dev
```

Open http://localhost:3000. The page is server-rendered and URL-driven: every filter combination (`/?brand=…&city=…&status=…`) is a shareable link.

## Checks

```bash
pnpm lint          # eslint-config-next: Next/React conventions
pnpm lint:oxlint   # vendored anti-slop rules: TypeScript evidence patterns
pnpm exec tsc --noEmit
pnpm build
```

`pnpm lint:fix` runs both linters with autofix. The anti-slop plugin is
vendored under `tools/oxlint/anti-slop/` and configured in `oxlint.config.mts`;
its provenance and update notes are in that directory's `UPSTREAM.md`. It is
deliberately a local copy, not a dependency, so rules can be changed here.

## Notes

- Data is written by the Rust ETL in the repo root (see the root README); this app is strictly read-only.
- Package manager is pnpm; `pnpm-lock.yaml` is the lockfile. If pnpm flags ignored build scripts, run `pnpm approve-builds`.
