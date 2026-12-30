import { unstable_cache } from "next/cache";

import { sql } from "./db";
import { activeFilter } from "./href";
import type { ActionRow, DimCount, Filters, RunSummary } from "./types";

const CACHE = { revalidate: 1800 };

const toInt = (v: unknown): number =>
  typeof v === "string" ? parseInt(v, 10) : Number(v ?? 0);

const OUTLET_KEY =
  "lower(replace(replace(coalesce(outlet_type, ''), '-', ' '), '_', ' '))";
const SUPPLY_CHAIN_TYPES =
  "('quick commerce', 'quick commerce dark store', 'warehouse', 'cold storage')";

function actionFilter(f: Filters) {
  const params: unknown[] = [];
  const conds: string[] = [];

  const eq = (col: string, v: string | undefined) => {
    const val = activeFilter(v);
    if (val) {
      params.push(val);
      conds.push(`${col} = $${params.length}`);
    }
  };

  eq("brand", f.brand);
  eq("city", f.city);
  eq("status", f.status);
  eq("action_type", f.action_type);
  eq("outlet_type", f.outlet_type);

  if (f.scope === "local") conds.push(`${OUTLET_KEY} NOT IN ${SUPPLY_CHAIN_TYPES}`);

  const q = f.q?.trim();
  if (q) {
    const like = `%${q}%`;
    params.push(like);
    conds.push(
      `(establishment ILIKE $${params.length} OR brand ILIKE $${params.length} OR area ILIKE $${params.length})`,
    );
  }
  if (f.from) {
    params.push(f.from);
    conds.push(`action_date >= $${params.length}`);
  }
  if (f.to) {
    params.push(f.to);
    conds.push(`action_date <= $${params.length}`);
  }

  return { where: conds.length ? `WHERE ${conds.join(" AND ")}` : "", params };
}

export const listActions = unstable_cache(
  async (f: Filters, opts: { limit: number; offset: number }) => {
    const { where, params } = actionFilter(f);
    const limit = Math.min(Math.max(opts.limit, 1), 200);
    const offset = Math.max(Math.floor(opts.offset), 0);
    return (await sql(
      `SELECT * FROM actions ${where} ORDER BY action_date DESC, id DESC
       LIMIT $${params.length + 1} OFFSET $${params.length + 2}`,
      [...params, limit, offset],
    )) as ActionRow[];
  },
  ["list-actions", "v4"],
  CACHE,
);

export const getAction = unstable_cache(
  async (id: number): Promise<ActionRow | null> => {
    const rows = (await sql("SELECT * FROM actions WHERE id = $1", [
      id,
    ])) as ActionRow[];
    return rows[0] ?? null;
  },
  ["get-action", "v2"],
  CACHE,
);

// Each set of choices respects the other filters, including the search term.
async function counts(column: "status" | "city", filters: Filters) {
  const { where, params } = actionFilter(filters);
  return (await sql(
    `SELECT ${column} AS key, count(*)::int AS n FROM actions ${where}
     GROUP BY ${column} ORDER BY n DESC, key`,
    params,
  )) as DimCount[];
}

export const getStats = unstable_cache(
  async (filters: Filters) => {
    const { where, params } = actionFilter({ ...filters, scope: "all" });
    const [runs, byStatus, byCity, supply] = await Promise.all([
      sql(`SELECT finished_at, actions_upserted::int AS writes,
            status = 'ok' AND NOT coalesce((details->>'degraded')::boolean, false) AS complete
           FROM fetch_runs WHERE finished_at IS NOT NULL
             AND details->>'source' IS DISTINCT FROM 'manual_backfill'
           ORDER BY id DESC LIMIT 1`),
      counts("status", { ...filters, status: undefined }),
      counts("city", { ...filters, city: undefined }),
      sql(`SELECT count(*)::int AS n FROM actions ${where}
           ${where ? "AND" : "WHERE"} ${OUTLET_KEY} IN ${SUPPLY_CHAIN_TYPES}`, params),
    ]);
    const totalActions = byStatus.reduce((sum, row) => sum + row.n, 0);
    const status = activeFilter(filters.status);
    return {
      totalActions,
      total: status ? byStatus.find((row) => row.key === status)?.n ?? 0 : totalActions,
      supplyMatches: toInt((supply as { n: number }[])[0]?.n),
      lastRun: (runs as RunSummary[])[0],
      byStatus,
      byCity: byCity.filter((row) => row.key),
    };
  },
  ["get-stats", "v6"],
  CACHE,
);
