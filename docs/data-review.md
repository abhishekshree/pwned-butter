# Data review, 31 December 2026

## Torii

The [Economic Times](https://economictimes.indiatimes.com/news/new-updates/gauri-khans-khar-restaurant-torii-moves-bombay-hc-against-fda-licence-suspension-tukaram-mundhe-defends-action/articleshow/136672072.cms) dates the suspension order to December 9. The [Indian Express](https://indianexpress.com/article/cities/mumbai/gauri-khan-torii-95-percent-tukaram-mundhe-fda-reinspection-reopens-11018125/) reports the inspection on December 8, the court withdrawal on December 14 and the reopening on December 23.

Five rows used publication dates. The old prompt and Rust fallback both allowed this. We corrected the suspension (421) and reopening (532) and removed three repeat reports (502, 517, 535). The records cannot tell us which path supplied each date.

## December coverage

Of 29 [scheduled runs](https://github.com/abhishekshree/pwned-butter/actions/workflows/scrape.yml?query=event%3Aschedule) through Dec 30 UTC, 20 reported writes, three reported none and six passed despite failed triage (Dec 2 to 6 and [Dec 27](https://github.com/abhishekshree/pwned-butter/actions/runs/52110158856)). The old counters recorded 104 writes and 222 model calls. They cannot establish how many distinct articles or events we missed.

Of 167 December rows across all import paths, 78 arrived more than 72 hours after publication. A three-day cutoff would risk missing late reports.

A second transaction removed 32 duplicate reports or aggregate rows and three unsupported actions. A [Mumbai University canteen fine](https://indianexpress.com/article/cities/mumbai/tukaram-mundhe-fda-mumbai-university-nsci-british-brewing-company-garbage-10975371/) did not establish a suspension. Two [Kalyan Blinkit records](https://economictimes.indiatimes.com/news/new-updates/rat-allegedly-spotted-inside-ice-cream-freezer-at-blinkit-store-in-kalyan-sparks-food-safety-concerns/articleshow/133270176.cms) described a request for inspection.

The transaction also corrected 11 records. Rows 512, 513 and 520 retain the December 21 reporting date with an explicit note about the December 18 to 20 operation. Their exact action dates remain unknown. The verified total fell from 416 to 381. No schema changes were needed.

## Matching limits

The [matcher](../src/matching.rs) can merge branches in one city. The [database check](../src/db.rs) compares same-type actions up to ten days apart and treats reopenings separately. The unique key on URL, establishment and date can suppress distinct actions in one story.

## Missing reports to review

These are leads from the December 31 review. Check for later imports before any [manual backfill](manual-backfill.md). All eight named suspensions below concern Mumbai. Keep individual violations empty unless the source attributes them to that outlet.

| Action date | Already recorded | Missing outlets |
| --- | --- | --- |
| [Dec 21](https://www.freepressjournal.in/mumbai/fda-suspends-licences-of-six-hotels-and-restaurants-zeptos-borivali-facility-over-food-safety-violations) | Santosham Pure Veg and Cafe Gulshan | Anwar Hasmat Restaurant (Chakala), Mini Flora Chinese Corner (Andheri East), Ameya Hotel (Bandra East), Gujarat Hindu Hotel (Vile Parle), Zepto Limited (Shimpoli Road, Borivali West) |
| [Dec 23](https://www.ndtvprofit.com/india/tukaram-mundhe-led-maharashtra-fda-suspends-licences-of-bodhi-caf-juhu-vile-parle-gymkhana-club-over-food-safety-violations-12509258) | Bodhi Cafe and Juhu Vile Parle Gymkhana | Bharat Hindu Hotel (Vile Parle East), Bay Leaf Restaurant (Janki Kutir, Juhu), Koliwada Chicken and Fish Fry Corner (Chunabhatti East) |

[Scarlett House Cafe](https://www.moneycontrol.com/entertainment/malaika-arora-s-bandra-restaurant-scarlett-house-reopens-after-tukaram-mundhe-led-fda-suspended-its-license-over-burnt-oils-and-unhygienic-kitchen-article-14111019.html) reopened by December 24. The December 23 permission alone does not establish the day service resumed. Retain suspension 412 separately.

The December 28 to 29 drive covered [18 further suspensions](https://www.ndtvprofit.com/india/bandra-juhu-andheri-eateries-face-action-in-fda-crackdown-bandstand-pantry-burger-king-unit-on-list-12531483), including [Burger King and Achija](https://indianexpress.com/article/cities/mumbai/maharashtra-fda-tukaram-mundhe-achija-meraki-burger-king-shut-11027364/). Coverage appeared after the December 30 run. Check subsequent runs and confirm per-outlet dates before adding them.
