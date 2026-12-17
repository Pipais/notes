#!/usr/bin/env bash
# Escribe en la salida la sección «## <versión>» de CHANGELOG.md, sin el título ni las
# líneas vacías de los bordes. Falla si no existe o está vacía: el flujo de releases lo
# usa para que ninguna versión salga sin sus novedades.
#
#   ./scripts/novedades.sh 0.3.0
set -euo pipefail

VERSION=${1:?Uso: scripts/novedades.sh X.Y.Z}
cd "$(dirname "$0")/.."

SECCION=$(awk -v titulo="## $VERSION" '
    $0 == titulo { dentro = 1; next }
    dentro && /^## / { exit }
    dentro { lineas[++n] = $0 }
    END {
        primera = 1
        while (primera <= n && lineas[primera] ~ /^[[:space:]]*$/) primera++
        while (n >= primera && lineas[n] ~ /^[[:space:]]*$/) n--
        for (i = primera; i <= n; i++) print lineas[i]
    }
' CHANGELOG.md)

if [ -z "$SECCION" ]; then
    echo "CHANGELOG.md no tiene la sección «## ${VERSION}» (o está vacía)." >&2
    exit 1
fi
printf '%s\n' "$SECCION"
