# Port cost by tool and model

From November 23 to December 20, 2026, the available logs cover 159,058 model calls in 2,349 sessions and about 20.3 billion tokens. The estimated cost at [OpenRouter list prices](https://openrouter.ai/api/v1/models) is **$11,251**. This estimate uses token rates, including long prompts and one-hour cache writes where applicable. It excludes subscription fees.

Reading 19.0 billion cached tokens cost an estimated $3,973. At full input prices, those reads would have cost about $80,427.

## December 16–20

From December 16 at 08:33 UTC up to December 20 at 13:21 UTC, the available logs add **$525.50** across 9,659 calls. Codex accounted for $410.47 and Antigravity for $115.03. No additional Claude Code calls appeared in the available project logs.

| Tool | Model | Calls | Input | Cache read | Cache write | Output | Cost |
|---|---|---:|---:|---:|---:|---:|---:|
| Codex | GPT-6.3 Astra | 4,952 | 6,761,874 | 524,049,292 | 0 | 887,720 | $299.22 |
| Codex | GPT-6.2 Astra | 2,023 | 2,677,743 | 195,773,015 | 0 | 286,120 | $111.18 |
| Codex | GPT-6.2 Sol | 4 | 26,154 | 70,577 | 0 | 834 | $0.07 |
| Antigravity | Gemini 4 Neon | 1,520 | 10,391,905 | 183,709,436 | 0 | 1,680,905 | $83.95 |
| Antigravity | Gemini 4 Hydrogen | 1,059 | 6,663,909 | 31,723,244 | 0 | 1,739,072 | $25.42 |
| Antigravity | Gemini 4 Carbon | 5 | 42,486 | 116,858 | 0 | 32,889 | $0.85 |
| Antigravity | Claude Opus 5.5 | 96 | 325,092 | 12,670,760 | 0 | 49,148 | $4.82 |
| **All** | | **9,659** | **26,889,163** | **948,113,182** | **0** | **4,676,688** | **$525.50** |

Of the 323 active sessions, 322 were new and one Codex session continued from the previous period. The estimate uses December 20 OpenRouter rates, with Hydrogen variants grouped at the base model rate. Totals use unrounded costs, so displayed rows may differ by a cent.

## December 12–16

The 30 additional sessions cost an estimated **$292.00**. Claude Code accounted for $54.32, Codex for $201.42 and Antigravity for $36.26.

| Tool | Model | Calls | Input | Cache read | Cache write | Output | Cost |
|---|---|---:|---:|---:|---:|---:|---:|
| Claude Code | Claude Opus 5.5 | 843 | 1,734 | 152,817,181 | 1,907,628 | 423,498 | $54.30 |
| Claude Code | Claude Haiku 5.5 | 3 | 6 | 54,289 | 82,563 | 17,293 | $0.02 |
| Codex | GPT-6.3 Astra | 2,982 | 3,534,090 | 378,020,268 | 0 | 547,148 | $201.37 |
| Codex | GPT-6 Luna | 65 | 79,250 | 3,965,206 | 0 | 13,789 | $0.05 |
| Antigravity | Gemini 4 Neon | 353 | 3,141,389 | 119,888,511 | 0 | 295,244 | $31.84 |
| Antigravity | Claude Opus 5.5 | 57 | 685,162 | 5,577,111 | 0 | 28,415 | $4.42 |
| **All** | | **4,303** | **7,441,631** | **660,322,566** | **1,990,191** | **1,325,387** | **$292.00** |

The cutoff was December 16 at 08:33 UTC. Available RSCode records cover December 12 and 15 for Antigravity, December 15 for Claude Code and December 15–16 for Codex. Missing days may understate the total. Each Claude message ID, Codex usage increment and Antigravity request counts once. Input excludes cached tokens.

## November 23–December 11

The original estimate covers 1,997 sessions, including subagents. The cumulative figures use the rounded totals below.

| Model | Calls | Input | Cache read | Cache write | Output | Cost |
|---|---:|---:|---:|---:|---:|---:|
| Claude Opus 5.5 | 135,350 | 0.27 M | 17,009 M | 1,034 M | 68.6 M | $10,055 |
| Claude Mythos 5.2 | 2,159 | 0.0046 M | 192.4 M | 14.4 M | 2.4 M | $310 |
| Claude Fable 5.2 | 227 | 0.0005 M | 49.7 M | 2.4 M | 0.2 M | $42 |
| Claude Haiku 5.5 | 5,793 | 89.0 M | 48.7 M | 14.9 M | 10.1 M | $25 |
| GPT-6 Luna | 1,567 | 5.4 M | 126.1 M | 0 | 0.7 M | $2 |
| **All** | **145,096** | **95 M** | **17,426 M** | **1,066 M** | **81.8 M** | **$10,434** |
