export type ActionRow = {
  id: number;
  establishment: string;
  area: string | null;
  city: string | null;
  state: string;
  brand: string | null;
  operator: string | null;
  outlet_type: string | null;
  action_type: string;
  action_date: string;
  // Derived by the DB CASE from action_type (see migrations/0001_init.sql).
  status: string;
  violations: string[];
  compliance_score: number | null;
  fssai_number: string | null;
  details: string | null;
  platforms: string[];
  source_url: string;
  source_publisher: string | null;
  source_headline: string | null;
  published_at: string | null;
  created_at: string;
  updated_at: string;
};

export type DimCount = { key: string; n: number };

export type RunSummary = {
  finished_at: string;
  writes: number;
  complete: boolean;
};

export type OutletScope = "local" | "all";

export type Filters = {
  brand?: string;
  city?: string;
  status?: string;
  action_type?: string;
  outlet_type?: string;
  scope?: OutletScope;
  q?: string;
  from?: string;
  to?: string;
};
