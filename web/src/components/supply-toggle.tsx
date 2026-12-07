"use client";

import { useOptimistic, useTransition } from "react";
import { useRouter } from "next/navigation";

import { cn } from "@/lib/utils";
import { formatNumber } from "@/lib/format";
import { buildHref } from "@/lib/href";
import type { Filters, ScopeCounts } from "@/lib/types";

export function SupplyToggle({
  filters,
  counts,
}: {
  filters: Filters;
  counts: ScopeCounts;
}) {
  const router = useRouter();
  const checked = filters.scope === "all";
  const total = counts.quick_commerce + counts.warehouse;
  const [on, setOn] = useOptimistic(checked);
  const [pending, startTransition] = useTransition();

  return (
    <button
      type="button"
      role="switch"
      aria-checked={on}
      aria-busy={pending}
      disabled={total === 0}
      onClick={() => {
        const next = !on;
        startTransition(() => {
          setOn(next);
          router.replace(
            buildHref({ ...filters, scope: next ? "all" : "local" }),
            { scroll: false },
          );
        });
      }}
      title="Include quick-commerce dark stores and warehouses"
      className="inline-flex cursor-pointer items-center gap-2 rounded-sm py-1 -my-1 text-xs text-muted-foreground transition-colors hover:text-foreground focus-visible:ring-2 focus-visible:ring-ring disabled:cursor-not-allowed disabled:opacity-50"
    >
      <span
        className={cn(
          "relative inline-flex h-4 w-7 shrink-0 items-center rounded-full border transition-colors",
          on ? "border-primary bg-primary" : "border-border bg-muted",
        )}
      >
        <span
          className={cn(
            "size-3 rounded-full bg-background shadow-sm transition-transform",
            on ? "translate-x-2.5" : "translate-x-0.5",
          )}
        />
      </span>
      <span>Quick commerce</span>
      <span className="tabular-nums">{formatNumber(total)}</span>
    </button>
  );
}
