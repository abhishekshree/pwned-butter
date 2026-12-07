import type { Metadata } from "next";
import Link from "next/link";
import { notFound } from "next/navigation";
import { ArrowLeft, ArrowUpRight, MapPin } from "lucide-react";

import { ShareButton } from "@/components/share-button";
import { ThemeToggle } from "@/components/theme-toggle";
import { buttonVariants } from "@/components/ui/button";
import {
  STATUS_CONFIG,
  actionTypeLabel,
  formatDate,
  humanize,
  outletTypeLabel,
} from "@/lib/format";
import { getAction } from "@/lib/queries";
import { cn } from "@/lib/utils";

export const dynamic = "force-dynamic";

type Props = { params: Promise<{ id: string }> };

function actionId(raw: string): number | null {
  if (!/^\d+$/.test(raw)) return null;
  const id = Number(raw);
  return Number.isSafeInteger(id) && id > 0 ? id : null;
}

export async function generateMetadata({ params }: Props): Promise<Metadata> {
  const { id: raw } = await params;
  const id = actionId(raw);
  const action = id ? await getAction(id) : null;
  if (!action) return { title: "Record not found" };

  const where = [action.area, action.city].filter(Boolean).join(", ");
  const title = `${action.establishment}: ${actionTypeLabel(action.action_type)}`;
  const description =
    action.details ??
    `${action.establishment}${where ? ` in ${where}` : ""}: ${actionTypeLabel(action.action_type)} on ${formatDate(action.action_date)}.`;

  return {
    title,
    description,
    openGraph: {
      title,
      description,
      type: "article",
      siteName: "The Food Safety Record",
      publishedTime: action.published_at ?? undefined,
      images: ["/opengraph-image.png"],
    },
    twitter: {
      card: "summary_large_image",
      title,
      description,
      images: ["/opengraph-image.png"],
    },
  };
}

export default async function ActionPage({ params }: Props) {
  const { id: raw } = await params;
  const id = actionId(raw);
  const action = id ? await getAction(id) : null;
  if (!action) notFound();

  const loc = [action.area, action.city].filter(Boolean).join(", ");
  const status = STATUS_CONFIG[action.status] ?? {
    label: humanize(action.status),
    tone: "text-muted-foreground",
  };
  const shareTitle = `${action.establishment}: ${actionTypeLabel(action.action_type)}`;
  const shareText = `${action.establishment}${loc ? ` in ${loc}` : ""}: ${actionTypeLabel(action.action_type)} on ${formatDate(action.action_date)}.`;

  return (
    <>
      <header className="border-b border-border bg-background/90 backdrop-blur-md">
        <div className="mx-auto flex max-w-4xl items-center justify-between gap-4 px-4 py-3 sm:px-6">
          <Link
            href="/"
            className="flex items-center gap-2.5 rounded-sm focus-visible:ring-2 focus-visible:ring-ring"
          >
            <span className="flex size-8 items-center justify-center rounded-md bg-primary font-heading text-xs font-bold text-primary-foreground">
              FDA
            </span>
            <span className="text-sm font-semibold tracking-tight text-foreground">
              Maharashtra
            </span>
          </Link>
          <div className="flex items-center gap-1">
            <ThemeToggle />
            <Link
              href="/"
              className={cn(
                buttonVariants({ variant: "ghost", size: "sm" }),
                "gap-1",
              )}
            >
              <ArrowLeft className="size-3.5" aria-hidden="true" />
              All records
            </Link>
          </div>
        </div>
      </header>

      <main
        id="main"
        className="mx-auto w-full max-w-3xl flex-1 px-4 pt-8 pb-12 sm:px-6 sm:pt-12"
      >
        <article>
          <p className="text-xs text-muted-foreground">Enforcement record</p>

          <div className="mt-3 flex flex-wrap items-start justify-between gap-4">
            <div className="min-w-0">
              <h1 className="font-heading text-3xl font-semibold tracking-tight text-foreground text-balance sm:text-4xl">
                {action.establishment}
              </h1>
              <p className="mt-2 text-sm text-muted-foreground">
                {actionTypeLabel(action.action_type)}
                {action.outlet_type && action.outlet_type !== "other"
                  ? ` · ${outletTypeLabel(action.outlet_type)}`
                  : null}
              </p>
            </div>
            <span
              className={cn(
                "shrink-0 rounded-full border border-current/20 px-3 py-1 text-xs font-medium",
                status.tone,
              )}
            >
              {status.label}
            </span>
          </div>

          <div className="mt-4 flex flex-wrap items-center gap-x-5 gap-y-2 text-xs text-muted-foreground">
            <span className="tabular-nums">
              {formatDate(action.action_date)}
            </span>
            {loc ? (
              <span className="inline-flex items-center gap-1">
                <MapPin className="size-3" aria-hidden="true" />
                {loc}
              </span>
            ) : null}
          </div>

          <div className="mt-8 space-y-5">
            <section className="rounded-lg border border-border bg-card p-5 sm:p-6">
              <h2 className="font-heading text-lg font-semibold tracking-tight text-foreground">
                What was found
              </h2>
              {action.details ? (
                <p className="mt-2 text-sm leading-relaxed text-foreground/80">
                  {action.details}
                </p>
              ) : (
                <p className="mt-2 text-sm text-muted-foreground">
                  No further detail was reported.
                </p>
              )}
              {action.violations?.length ? (
                <ul className="mt-4 space-y-1.5">
                  {action.violations.map((violation) => (
                    <li
                      key={violation}
                      className="flex gap-2 text-sm leading-snug text-muted-foreground"
                    >
                      <span className="mt-1.5 size-1 shrink-0 rounded-full bg-status-suspended" />
                      <span>{violation}</span>
                    </li>
                  ))}
                </ul>
              ) : null}
            </section>

            <section className="rounded-lg border border-border bg-card p-5 sm:p-6">
              <h2 className="font-heading text-lg font-semibold tracking-tight text-foreground">
                Source
              </h2>
              <p className="mt-2 text-sm text-muted-foreground">
                {action.source_publisher ?? "News report"}
                {action.published_at
                  ? ` · ${formatDate(action.published_at)}`
                  : null}
              </p>
              {action.source_headline ? (
                <p className="mt-1 text-sm text-foreground/80">
                  {action.source_headline}
                </p>
              ) : null}
              <a
                href={action.source_url}
                target="_blank"
                rel="noopener noreferrer"
                className="mt-3 inline-flex items-center gap-1 text-sm font-medium text-primary hover:underline focus-visible:ring-2 focus-visible:ring-ring"
              >
                Read the report
                <ArrowUpRight className="size-3.5" aria-hidden="true" />
              </a>
            </section>
          </div>

          <div className="mt-6 flex flex-wrap items-center gap-3 border-t border-border pt-6">
            <ShareButton title={shareTitle} text={shareText} />
            <Link
              href="/"
              className={cn(
                buttonVariants({ variant: "ghost", size: "sm" }),
                "gap-1.5",
              )}
            >
              All records
            </Link>
          </div>

          <p className="mt-8 text-xs leading-relaxed text-muted-foreground">
            Unofficial compilation from public reporting. Record {action.id}.
          </p>
        </article>
      </main>
    </>
  );
}
