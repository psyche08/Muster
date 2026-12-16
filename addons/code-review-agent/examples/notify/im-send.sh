#!/bin/sh
# Example [notify] command: post review-agent's message to a chat bot's HTTP
# endpoint. review-agent writes the message to stdin and sets REVIEW_AGENT_*
# variables; adapt the request to whatever your IM bot accepts.
#
#   IM_SEND_URL   the bot's endpoint, e.g. https://im-bot.example.com/send
set -eu
text=$(cat)
jq -n --arg to "${REVIEW_AGENT_REPLY_TO:-}" --arg text "$text" \
  --arg review "${REVIEW_AGENT_REVIEW:-}" --arg kind "${REVIEW_AGENT_KIND:-}" \
  '{to: $to, text: $text, review: $review, kind: $kind}' |
  curl -fsS --max-time 20 -X POST -H 'Content-Type: application/json' --data-binary @- "$IM_SEND_URL" >/dev/null
