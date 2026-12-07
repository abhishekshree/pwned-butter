"use client";

import { Check, Share2 } from "lucide-react";
import { useState } from "react";

import { buttonVariants } from "@/components/ui/button";
import { cn } from "@/lib/utils";

export function ShareButton({
  title,
  text,
  url,
  compact = false,
}: {
  title: string;
  text: string;
  url?: string;
  compact?: boolean;
}) {
  const [copied, setCopied] = useState(false);

  async function share() {
    const href = url
      ? new URL(url, window.location.origin).toString()
      : window.location.href;
    if (navigator.share) {
      try {
        await navigator.share({ title, text, url: href });
        return;
      } catch (error) {
        if (error instanceof Error && error.name === "AbortError") return;
      }
    }
    try {
      await navigator.clipboard.writeText(href);
      setCopied(true);
      window.setTimeout(() => setCopied(false), 2000);
    } catch {
      window.prompt("Copy this link", href);
    }
  }

  return (
    <button
      type="button"
      onClick={(event) => {
        event.preventDefault();
        event.stopPropagation();
        void share();
      }}
      aria-label={compact ? `Share ${title}` : undefined}
      title={compact ? "Share record" : undefined}
      className={
        compact
          ? "inline-flex size-8 shrink-0 items-center justify-center rounded-md text-muted-foreground transition-colors hover:bg-muted hover:text-foreground focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring"
          : cn(
              buttonVariants({ variant: "link", size: "sm" }),
              "gap-1.5 px-0 text-sm underline decoration-primary/30 underline-offset-4 hover:decoration-primary",
            )
      }
    >
      {copied ? (
        <Check
          className={compact ? "size-4 text-primary" : "size-3.5"}
          aria-hidden="true"
        />
      ) : (
        <Share2
          className={compact ? "size-4" : "size-3.5"}
          aria-hidden="true"
        />
      )}
      <span className={compact ? "sr-only" : undefined} aria-live="polite">
        {copied ? "Link copied" : compact ? "" : "Share"}
      </span>
    </button>
  );
}
