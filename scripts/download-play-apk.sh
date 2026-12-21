#!/usr/bin/env bash
# Scarica da Google Play l'APK universale dell'ultima build sul canale internal.
# È firmato da Play, quindi chi lo installa può poi aggiornare dallo store e viceversa.
#
#   DROPLINK_PLAY_SA_JSON=play-sa.json scripts/download-play-apk.sh DropLink.apk
set -euo pipefail
OUT="$1"
API=https://androidpublisher.googleapis.com/androidpublisher/v3/applications/it.adaptit.droplink

b64() { openssl base64 -A | tr '+/' '-_' | tr -d '='; }
JWT="$(printf '{"alg":"RS256","typ":"JWT"}' | b64).$(jq -c '{iss: .client_email, scope: "https://www.googleapis.com/auth/androidpublisher",
  aud: "https://oauth2.googleapis.com/token", iat: (now | floor), exp: (now + 600 | floor)}' "$DROPLINK_PLAY_SA_JSON" | b64)"
SIGNATURE="$(printf %s "$JWT" | openssl dgst -sha256 -sign <(jq -r .private_key "$DROPLINK_PLAY_SA_JSON") | b64)"
TOKEN="$(curl -fsS https://oauth2.googleapis.com/token -d grant_type=urn:ietf:params:oauth:grant-type:jwt-bearer \
  -d "assertion=$JWT.$SIGNATURE" | jq -r .access_token)"
play() { curl -fsS -H "Authorization: Bearer $TOKEN" "$@"; }

CODE="$(play "$API/tracks/internal/releases" | jq '[.releases[].activeArtifacts[].versionCode] | max')"
# Subito dopo l'upload Play può non aver ancora generato gli APK.
for _ in {1..20}; do
  ID="$(play "$API/generatedApks/$CODE" | jq -r 'first(.generatedApks[]?.generatedUniversalApk.downloadId // empty)' || true)"
  [ -n "$ID" ] && break
  sleep 30
done
play -L -o "$OUT" "$API/generatedApks/$CODE/downloads/$ID:download?alt=media"
echo "APK universale di Play, versionCode $CODE: $OUT"
