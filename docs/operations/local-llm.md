# Local models (Qwen3.5-9B and d1-2B on the workstation)

Two small models run at home. The chat model is Qwen3.5-9B (IQ4_XS GGUF) under llama.cpp's `llama-server`, on the workstation's RTX 4060 Ti. The AMD card keeps the desktop and Sunshine; RustDesk shares the 4060 Ti, so the model is sized to leave at least 1.5 GB of its 8 GB free. Measured 2026-11-13: 5.36 GB used in all while generating (RustDesk 0.3 GB of it), about 48 tokens a second.

Everything reaches it through the LiteLLM gateway route `local (qwen3.5-9b)`, never by host and port. That route is priced 0 and has no fallback: when the workstation is off or asleep, a call fails instead of moving to a paid model.

A second, smaller model runs beside it on the CPU: Liquid's d1-2B (Q8_0 GGUF, about 1.8 GB), a decision model. It answers typed questions (`choice`, `noul`, `score`) over a state with a probability per allowed answer, never free text, so a reply can never be off-format. The gateway serves it as route `decide (d1-2b)` on `/v1/systemone`, priced 0 with no fallback, like the Qwen route. It is on trial as comms tier 2 (plan `linked-wibbling-pinwheel`; results in the comms skill's `SKILL.md`, "Measuring tier 2").

## Pieces

| Piece | Where | Owns |
|---|---|---|
| Server | `.config/systemd/user/llama-server.service` (this repo) | model file, context, GPU pin, flags; listens on `:8780` |
| Decision server | `.config/systemd/user/llama-decide.service` (this repo) | d1-2B on CPU (`--device none`, 8 threads, `Nice=10`); listens on `:8781` |
| Install | `install.sh --with llm` (`setup_local_llm` in `install_arch.sh`) | packages `llama-cpp` + `ggml-cuda`, both model downloads and checksums, the UFW rules, enabling both units |
| Gateway route | home-config `apps/litellm/config.yaml`, README "Local model key" | the routes `local (qwen3.5-9b)` and `decide (d1-2b)`, their no-fallback rule, the `ask-local` key |
| Client route | private overlay `.config/agentctl/routes/gateway-local.route` | gateway URL, model name, key file |
| Terminal client | `.local/bin/ask-local` (this repo), the fleet crate's `ask-local` front, code in `.local/src/fleet/src/ask_local/` | one-shot, stdin, `--json`, `--schema`, `--chat`, `--free` |
| Free fallback route | private overlay `.config/agentctl/routes/gateway-free.route` | the gateway's `free-qwen (qwen3.8-27b)` on Groq, on the `fleet-nim` key; used only by `ask-local --free` |
| Claude Code | skill `local-model` (private overlay) | when an agent hands a job to `ask-local` |

## Use it

```
ask-local "explain what a GGUF file is in two sentences"
git diff --staged | ask-local "write a one-line commit message"
ask-local --json "three fruits as {\"fruits\": [..]}"
ask-local --schema person.json "extract the person: Ada Lovelace, born 1815"
ask-local --chat
```

From Claude Code, ask it to "use the local model" or run `/local-model <job>`. From opencode, run `ask-local` in its shell. Neither harness runs on the 9B itself: its 16K context is smaller than opencode's system prompt.

Good jobs: summaries, labels and triage, extracting fields to JSON, rewrites, commit-message drafts. Poor jobs: multi-step reasoning, math, facts it would have to recall, anything with tools.

## When the local model is down or busy: `--free`

```
git diff origin/main | ask-local --free "summarize this public diff in 5 bullets"
```

`--free` is the caller's statement that the input is public: no personal, work or client data. Only then does a call that got no answer from the local model (the workstation is off, a 429 or a 5xx) go once to route `gateway-free`, Groq's `free-qwen (qwen3.8-27b)`, declared as public data. A refused key (401, 403), an empty answer or a bad request stays a failure, since the free route would fail the same way. The route is not personal-safe, so `ask-local --route gateway-free` without `--free` is refused by the interlock.

Groq's free plan allows 30 requests a minute, 8K tokens a minute and 200K tokens a day per model (home-config `apps/litellm/config.yaml`, read 2026-11-19), and one gateway route is shared with the fleet's trials. The gateway route holds a lower request and token rate for every caller on the key, and is what refuses a shared overrun. `ask-local` keeps its own calls in `~/.local/state/ask-local/free-ledger` (one `epoch tokens` line per call, under `flock`) inside the minute and day limits named by `FREE_RPM`, `FREE_TPM` and `FREE_DAY_TOKENS` in the script, the day's share being half of Groq's, so fleet trials keep the rest. Each call counts as bytes/2 plus `--max-tokens`, an estimate that suits prose. A call over a limit is skipped and prints why; it is never waited out. A prompt of more than `(FREE_TPM - max-tokens) * 2` bytes never fits, so split it or leave `--free` off. `--free` falls back from the default local route only. <!-- skill-drift: ignore (the ledger is created on the first free call) -->

`--free` does not work with `--chat`. Callers surveyed 2026-11-25 for a public, small one-shot job: no script calls `ask-local`, only sessions through the `local-model` skill. The `agentctl-run` call agents (`comms`, `version-summary`, the inbox and judge agents) all declare `DATA_CLASS=personal` and sit on paid Claude or Lazer routes, so none moves to Groq.

## Check it

```
systemctl --user status llama-server llama-decide
curl -s localhost:8780/health localhost:8781/health
nvidia-smi --query-gpu=memory.used,memory.total --format=csv
ask-local "say ok"
```

## Troubleshooting

| Symptom | Cause | Fix |
|---|---|---|
| `ask-local: agentctl-run: unknown route 'gateway-local'` | the private overlay is not stowed on this machine | stow `~/.dotfiles-private`, or run on the workstation |
| `ask-local: the gateway refused the call, and the route sent no key (401)` | no `~/.local/state/ask-local/litellm.key` | mint it per home-config `apps/litellm/README.md` "Local model key", `chmod 600` <!-- skill-drift: ignore --> |
| `failed (500)` with a connection error, or a hang | llama-server is down, the workstation is off, or UFW drops :8780 from the LAN | `systemctl --user status llama-server`; `journalctl --user -u llama-server`; the gateway-pod check in the `decide (d1-2b)` row, on :8780 |
| unit shows `condition failed` | the model file is missing | `install.sh --with llm` downloads and checks it |
| `install.sh --with llm` stops with `UFW is inactive` | the server checks no key, so it only starts behind a firewall | allow SSH, `sudo ufw enable`, re-run |
| `--free skipped, ...` | the free route's minute or day window in the ledger is used up, or the prompt is too big for 8K tokens a minute | wait for the window, or run without `--free`; the ledger is `~/.local/state/ask-local/free-ledger` | <!-- skill-drift: ignore (the ledger is created on the first free call) -->
| `unknown route 'gateway-free'` after `--free` | the private overlay is not stowed on this machine | stow `~/.dotfiles-private` |
| `refused the key (401)` or a 403 naming the model | the key lacks the route | `/key/update` the key's `models` to include the route it named (`local (qwen3.5-9b)` or `decide (d1-2b)`) |
| a `decide (d1-2b)` call hangs with no request in `journalctl --user -u llama-decide`, or fails with a connection error | llama-decide is down, or UFW drops :8781 from the LAN (the rule `install.sh --with llm` adds is missing) | `systemctl --user status llama-decide`; from the gateway, `kubectl --context home-k3s -n ai-gateway exec deploy/litellm -- python3 -c "import socket; print(socket.create_connection(('<workstation LAN IP>', 8781), 5))"` (no sudo; a timeout is the firewall); then re-run `install.sh --with llm`, which adds the LAN rule (sudo) |
