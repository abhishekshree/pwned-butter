# Food safety tracker review, 31 December 2026

## One order, five articles, two events

The [Economic Times](https://economictimes.indiatimes.com/news/new-updates/gauri-khans-khar-restaurant-torii-moves-bombay-hc-against-fda-licence-suspension-tukaram-mundhe-defends-action/articleshow/136672072.cms) dates the suspension order to December 9. The [Indian Express](https://indianexpress.com/article/cities/mumbai/gauri-khan-torii-95-percent-tukaram-mundhe-fda-reinspection-reopens-11018125/) reports the inspection on December 8, the court withdrawal on December 14 and the reopening on December 23.

| Neon row | Stored in December | Why the old check allowed it | Reviewed result |
| --- | --- | --- | --- |
| 421 | 10, stop business | First report | Suspension order on Dec 9 |
| 502 | 14, suspension | Different day and label | Court update about 421 |
| 517 | 24, stop business | Fourteen days after 421 | Retrospective about 421 |
| 532 | 24, reopening | Separate event, correctly retained | Reopened Dec 23 |
| 535 | 10, suspension | Owner attribution changed the name | Another report of 421 |

All five dates matched publication dates. The old prompt and Rust fallback both allowed this. The stored rows cannot show which path assigned a given date. A one-off transaction corrected 421 and 532 and deleted 502, 517 and 535. The total fell from 419 to 416. The corrected date refers to the order, not when the restaurant received it.

## What the daily job achieved

I read the final counters from all 29 scheduled [GitHub runs](https://github.com/abhishekshree/pwned-butter/actions/workflows/scrape.yml?query=event%3Aschedule) returned for December through Dec 30 UTC. These totals exclude manual dispatches and backfills. They count runs, not distinct calendar days.

| Result | Runs |
| --- | ---: |
| One or more writes | 20 |
| Zero writes with no reported model failure | 3 |
| All triage models failed, job still green | 6 |

The jobs reported 104 writes and 222 model calls. The failed triage runs started Dec 2 through 6 and [Dec 27](https://github.com/abhishekshree/pwned-butter/actions/runs/52110158856). A write may be a duplicate. A quiet day may include missed reports. There is no independent completeness benchmark.

Neon contained 419 rows. Of 167 created in December across all ingestion paths, 78 arrived more than 72 hours after publication. A hard 72-hour cutoff risks losing late coverage. The old URL check recorded only sources that produced actions. The 2,552 articles labeled new by scheduled runs were enrichment results. The number of distinct articles cannot be recovered from those counters.

## Production cleanup

A second transaction removed 32 duplicate reports or aggregate rows and three unsupported actions. A [Mumbai University canteen fine](https://indianexpress.com/article/cities/mumbai/tukaram-mundhe-fda-mumbai-university-nsci-british-brewing-company-garbage-10975371/) did not establish a suspension. Two [Kalyan Blinkit records](https://economictimes.indiatimes.com/news/new-updates/rat-allegedly-spotted-inside-ice-cream-freezer-at-blinkit-store-in-kalyan-sparks-food-safety-concerns/articleshow/133270176.cms) described a request for inspection.

The transaction also corrected 11 records. Rows 512, 513 and 520 retain the December 21 reporting date with an explicit note about the December 18 to 20 operation. Their exact action dates remain unknown. The verified total fell from 416 to 381. No schema changes were needed.

## Missing reports to review

These are leads from the December 31 review. Check for later imports before any [manual backfill](manual-backfill.md). All eight named suspensions below concern Mumbai. Keep individual violations empty unless the source attributes them to that outlet.

| Action date | Already recorded | Missing outlets |
| --- | --- | --- |
| [Dec 21](https://www.freepressjournal.in/mumbai/fda-suspends-licences-of-six-hotels-and-restaurants-zeptos-borivali-facility-over-food-safety-violations) | Santosham Pure Veg and Cafe Gulshan | Anwar Hasmat Restaurant (Chakala), Mini Flora Chinese Corner (Andheri East), Ameya Hotel (Bandra East), Gujarat Hindu Hotel (Vile Parle), Zepto Limited (Shimpoli Road, Borivali West) |
| [Dec 23](https://www.ndtvprofit.com/india/tukaram-mundhe-led-maharashtra-fda-suspends-licences-of-bodhi-caf-juhu-vile-parle-gymkhana-club-over-food-safety-violations-12509258) | Bodhi Cafe and Juhu Vile Parle Gymkhana | Bharat Hindu Hotel (Vile Parle East), Bay Leaf Restaurant (Janki Kutir, Juhu), Koliwada Chicken and Fish Fry Corner (Chunabhatti East) |

[Scarlett House Cafe](https://www.moneycontrol.com/entertainment/malaika-arora-s-bandra-restaurant-scarlett-house-reopens-after-tukaram-mundhe-led-fda-suspended-its-license-over-burnt-oils-and-unhygienic-kitchen-article-14111019.html) reopened by December 24. The December 23 permission alone does not establish the day service resumed. Retain suspension 412 separately.

The December 28 to 29 drive covered [18 further suspensions](https://www.ndtvprofit.com/india/bandra-juhu-andheri-eateries-face-action-in-fda-crackdown-bandstand-pantry-burger-king-unit-on-list-12531483), including [Burger King and Achija](https://indianexpress.com/article/cities/mumbai/maharashtra-fda-tukaram-mundhe-achija-meraki-burger-king-shut-11027364/). Coverage appeared after the December 30 run. Check subsequent runs and confirm per-outlet dates before adding them.

## Rust review

Application with a shared internal library, edition 2024, Rust 1.100 (Cargo.toml:1-10). Verdicts describe the original behavior. Locations refer to the revised files.

| Group | Verdict | Evidence and fix |
| --- | --- | --- |
| Correctness | VIOLATED | The date fallback promoted later coverage to events. Require an action date and bound it by the local publication day (src/domain/types.rs:99, src/prompts/system.txt:15). Send the index that the extraction response must copy (src/llm/genai.rs:128). |
| Errors | VIOLATED | Failed triage appeared healthy. Save counters, mark incomplete runs as errors and exit unsuccessfully (src/db.rs:148, src/ingest/scrape.rs:30). Use typed decoding instead of dropping database errors (src/db.rs:73). |
| API design | OK | Candidate validation is centralized (src/domain/types.rs:94). Matching borrows its inputs (src/domain/types.rs:247). Secret values have a dedicated wrapper (src/config/secret.rs:5). |
| Idiom and clarity | OK | The four glob imports are test-only. Production clones retain source data or support concurrent requests, retries and ranking. No unsafe or narrowing casts found. |
| Documentation and tests | VIOLATED | README.md:10 previously promised Google News and 72 hours. The job uses Bing (src/ingest/news.rs:30). Added regression coverage for dates, source indexing, malformed responses, and ranking (src/ingest/scrape_test.rs:108, src/llm/genai_test.rs:133, src/ingest/news_test.rs:139). |

Keep the canonical URL check after redirects (src/ingest/news.rs:333), the distinct reopening rule (src/db.rs:60), and the transaction around action writes (src/db.rs:69).

Whole-tree mechanical checks used `rg -n --type rust`. Counts are matching lines.

| Pattern | Hits |
| --- | ---: |
| `unwrap\(\)\|expect\(` | 24, including three production invariants in src/ingest/news.rs:68,211 and src/ingest/rules.rs:36 |
| `\bas (u8\|u16\|u32\|u64\|i8\|i16\|i32\|i64\|usize\|isize\|f32)\b` | 0 |
| `use .*::\*;` | 4 |
| `unsafe` | 0 |
| `\.clone\(\)` | 20 |
| `ptrn\[\|\[[a-z_][a-z0-9_.]*\]` | 42, including attributes and test expressions |

## Remaining risk

The same-type check spans ten days because two inclusive five-day ranges overlap (src/db.rs:74, migrations/0005_unicode_dedup_constraint.sql:14). Broadening it could hide a second enforcement action. The matcher ignores area and can merge branches within a city (src/domain/types.rs:229,247). Headline triage now accepts roundups without outlet names (src/prompts/triage.txt:7). Lists can still fall outside the text budget (src/llm/genai.rs:122).

The existing unique key on source URL, establishment and date can still suppress distinct events in one article. Deleted links no longer resolve. The dashboard counts records under the other active filters (web/src/lib/queries.ts:100). The status belongs to a historical event. The data cannot prove whether a venue is open today.
