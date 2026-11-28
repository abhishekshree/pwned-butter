import { unstable_cache } from "next/cache";

import { sql } from "./db";
import { activeFilter } from "./href";
import type { ActionRow, DimCount, Filters, RunSummary, Stats } from "./types";

const CACHE = { revalidate: 1800 };

type DbValue = string | number | boolean | string[] | null;

type DbRow = Record<string, DbValue>;

const toInt = (v: DbValue | undefined): number => Number(v ?? 0);

function toStringArray(v: DbValue): string[] {
  return Array.isArray(v) ? v.map(String) : [];
}

async function queryRows<T extends DbRow>(text: string): Promise<T[]> {
  // SAFETY: the caller's SELECT aliases every column to the field it reads by name.
  return (await sql(text)) as T[];
}

function toActionRow(r: DbRow): ActionRow {
  return {
    id: toInt(r.id),
    establishment: String(r.establishment ?? ""),
    area: r.area == null ? null : String(r.area),
    city: r.city == null ? null : String(r.city),
    state: String(r.state ?? ""),
    brand: r.brand == null ? null : String(r.brand),
    operator: r.operator == null ? null : String(r.operator),
    outlet_type: r.outlet_type == null ? null : String(r.outlet_type),
    action_type: String(r.action_type ?? ""),
    action_date: String(r.action_date ?? ""),
    // Derived by the DB CASE from action_type (see migrations/0001_init.sql).
    status: String(r.status ?? ""),
    violations: toStringArray(r.violations),
    compliance_score: r.compliance_score == null ? null : Number(r.compliance_score),
    fssai_number: r.fssai_number == null ? null : String(r.fssai_number),
    details: r.details == null ? null : String(r.details),
    platforms: toStringArray(r.platforms),
    source_url: String(r.source_url ?? ""),
    source_publisher: r.source_publisher == null ? null : String(r.source_publisher),
    source_headline: r.source_headline == null ? null : String(r.source_headline),
    published_at: r.published_at == null ? null : String(r.published_at),
    created_at: String(r.created_at ?? ""),
    updated_at: String(r.updated_at ?? ""),
  };
}

export const listActions = unstable_cache(
  async (
    f: Filters,
    opts: { limit: number; offset: number },
  ): Promise<{ total: number; actions: ActionRow[] }> => {
    const params: DbValue[] = [];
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

    const q = f.q?.trim();

    if (q) {
      const like = `%${q}%`;
      params.push(like, like, like);
      conds.push(
        `(establishment ILIKE $${params.length - 2} OR brand ILIKE $${params.length - 1} OR area ILIKE $${params.length})`,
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

    const where = conds.length ? `WHERE ${conds.join(" AND ")}` : "WHERE true";
    const filterParams = [...params];
    const limit = Math.min(Math.max(opts.limit, 1), 200);
    const offset = Math.max(Math.floor(opts.offset), 0);

    const text = `SELECT actions.*, COUNT(*) OVER()::int AS total_count FROM actions ${where}
      ORDER BY action_date DESC, id DESC LIMIT $${filterParams.length + 1} OFFSET $${filterParams.length + 2}`;

    // SAFETY: SELECT actions.* returns exactly the columns mapped by toActionRow,
    // plus the integer total_count read below.
    const rows = (await sql(text, [...filterParams, limit, offset])) as DbRow[];

    const total = rows[0]
      ? toInt(rows[0].total_count)
      : offset
        ? toInt(
            // SAFETY: this SELECT returns one integer total_count column.
            (
              (await sql(
                `SELECT COUNT(*)::int AS total_count FROM actions ${where}`,
                filterParams,
              )) as DbRow[]
            )[0]?.total_count,
          )
        : 0;

    return {
      total,
      actions: rows.map(toActionRow),
    };
  },
  ["list-actions", "v3"],
  CACHE,
);

async function dims(col: string, limit?: number): Promise<DimCount[]> {
  const query = `SELECT COALESCE(NULLIF(${col}, ''), 'unknown') AS k, COUNT(*)::int AS n
     FROM actions GROUP BY k ORDER BY n DESC${limit ? " LIMIT $1" : ""}`;

  // SAFETY: the SELECT returns only the string key k and the integer count n.
  const rows = (await sql(query, limit ? [limit] : [])) as DbRow[];

  return rows.map((r) => ({
    key: String(r.k),
    n: toInt(r.n),
  }));
}

function normalizeRun(r: DbRow): RunSummary {
  return {
    id: toInt(r.id),
    started_at: String(r.started_at ?? ""),
    finished_at: r.finished_at ? String(r.finished_at) : null,
    status: String(r.status ?? ""),
    articles_seen: toInt(r.articles_seen),
    articles_new: toInt(r.articles_new),
    actions_upserted: toInt(r.actions_upserted),
    llm_calls: toInt(r.llm_calls),
    error: r.error ? String(r.error) : null,
  };
}

export const getStats = unstable_cache(
  async (): Promise<Stats> => {
    const [total, runs, byStatus, byActionType, byCity, byArea, range] = await Promise.all([
      queryRows<{ n: DbValue }>("SELECT COUNT(*)::int AS n FROM actions"),
      queryRows<DbRow>(`SELECT id::int AS id, started_at, finished_at, status,
            articles_seen::int AS articles_seen, articles_new::int AS articles_new,
            actions_upserted::int AS actions_upserted, llm_calls::int AS llm_calls, error
     FROM fetch_runs ORDER BY id DESC LIMIT 1`),
      dims("status"),
      dims("action_type"),
      dims("city", 8),
      dims("area", 50),
      queryRows<DbRow>(
        "SELECT MIN(action_date)::text AS min_d, MAX(action_date)::text AS max_d, COUNT(DISTINCT action_date)::int AS days FROM actions",
      ),
    ]);

    return {
      totalActions: total[0] ? toInt(total[0].n) : 0,
      lastRun: runs[0] ? normalizeRun(runs[0]) : null,
      byStatus,
      byActionType,
      byCity,
      byArea,
      dateRange: range[0]?.max_d
        ? {
            from: String(range[0].min_d ?? ""),
            to: String(range[0].max_d ?? ""),
            days: toInt(range[0].days),
          }
        : null,
    };
  },
  ["get-stats", "v4"],
  CACHE,
);
