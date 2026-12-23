#!/bin/bash
# Stands in for Superwhisper's command. Each test starts it through a link, and the folder of that
# link holds what it is to do and what it did.
cd "$(dirname "$0")" || exit 1
echo "$1" >> calls
case "$1" in
    status) echo '{"ready":true}' ;;
    models) cat mode ;;
    transcribe)
        # Each line of `busy` is one more refusal.
        if [ -s busy ]; then
            tail -n +2 busy > rest && mv rest busy
            echo '{"error":"Superwhisper is busy"}'
            exit 1
        fi
        [ $# = 2 ] || echo "$*" >> surplus
        cp "$2" "heard.wav"
        echo "$2" >> files
        printf '{"session_id":%s,"createdAt":%s,%s}' "$(cat latest_id)" "$(date +%s)" "$(cat answer)" > next
        echo '{"ok":true,"session_id":7}'
        ;;
    read)
        # The answer takes a moment. Until then the last dictation is the latest one.
        cat latest
        if [ -f next ] && [ ! -f stuck ]; then mv next latest; fi
        ;;
esac
