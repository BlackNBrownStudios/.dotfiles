# shellcheck shell=bash
# Test doubles for the mkt adapters' providers (bluesky-post, mastodon-post, discord-post). Load it
# after sandbox_init and call mkt_providers in setup: it writes each account's rbw entry and a curl
# stub, so nothing reaches a network or a vault. The stub logs each request (the -K config's url and
# headers, then the body) to $CURL_LOG and answers like the provider; MASTO_CODE sets the status a
# Mastodon post answers with.
mkt_providers() {
  mkdir -p "$RBW_FIXTURE/marketing" "$RBW_FIXTURE/discord"
  printf 'bnb.bsky.social' > "$RBW_FIXTURE/marketing/bluesky.username"
  printf 'app-pass-1234' > "$RBW_FIXTURE/marketing/bluesky"
  printf 'masto-token' > "$RBW_FIXTURE/marketing/mastodon"
  printf 'https://gamedev.place/\n' > "$RBW_FIXTURE/marketing/mastodon.uris"
  printf 'https://discord.com/api/webhooks/1/tok' > "$RBW_FIXTURE/discord/webhook_dodge"

  export CURL_LOG="$SANDBOX/curl.log"
  cat > "$SANDBOX/bin/curl" <<'STUB'
#!/usr/bin/env bash
out='' hdr='' data='' cfg='' w=''
while [ $# -gt 0 ]; do
  case "$1" in
    -o) out="$2"; shift 2 ;; -D) hdr="$2"; shift 2 ;; -K) cfg="$2"; shift 2 ;; -w) w="$2"; shift 2 ;;
    --data-binary) data="${2#@}"; shift 2 ;; -X|-H|--max-time) shift 2 ;; *) shift ;;
  esac
done
conf="$(cat "$cfg")"; url="$(sed -n 's/^url = "\(.*\)"$/\1/p' <<<"$conf")"
{ echo "== $url"; grep '^header' <<<"$conf"; [ -z "$data" ] || { cat "$data"; echo; }; } >> "$CURL_LOG"
code=200
case "$url" in
  *createSession) body='{"accessJwt":"jwt-1","did":"did:plc:abc","handle":"bnb.bsky.social"}' ;;
  *createRecord) body='{"uri":"at://did:plc:abc/app.bsky.feed.post/3kpost","cid":"c"}' ;;
  */api/v1/statuses) code="${MASTO_CODE:-200}"; body='{"url":"https://gamedev.place/@bnb/111"}' ;;
  *webhooks/1/tok\?wait=true) body='{"id":"m9","channel_id":"c7"}' ;;
  *webhooks/1/tok) body='{"guild_id":"g5","channel_id":"c7"}' ;;
  *) code=404 body='{}' ;;
esac
[ -z "$hdr" ] || : > "$hdr"
if [ -n "$out" ]; then printf '%s' "$body" > "$out"; else printf '%s' "$body"; fi
[ -z "$w" ] || printf '%s' "$code"
STUB
  chmod +x "$SANDBOX/bin/curl"
}
