#!/usr/bin/env python3
"""Genera la lista de palabras frecuentes en español del medidor de contraseñas.

Lee por la entrada estándar los 1-gramas en español de Google Books Ngram (versión
20200217, licencia CC BY 3.0), ya descomprimidos, y escribe las N palabras más usadas
entre 1970 y 2019, en minúsculas y de la más a la menos frecuente:

    URL=http://storage.googleapis.com/books/ngrams/books/20200217/spa
    for i in 0 1 2; do curl -sfL "$URL/1-0000$i-of-00003.gz" | gzip -dc; done \\
        | python3 -I scripts/palabras-frecuentes.py 30000 \\
        > crates/notes-app/dictionaries/frecuentes-es.txt

Solo cuenta palabras de 2 a 20 letras (con tildes, ü y ñ); suma las variantes de
mayúsculas (`gato`, `Gato`) y no cuenta las de las etiquetas gramaticales
(`gato_NOUN`), que repiten las mismas apariciones. Con `--conteos` añade el número de
apariciones a cada palabra (para revisar la lista).
"""

import re
import sys

DESDE, HASTA = 1970, 2019
WORD = re.compile(r"[a-záéíóúüñ]{2,20}")
# Una palabra con menos apariciones en un solo 1-grama no llega a la lista: así no se
# guardan millones de rarezas en memoria.
MINIMO = 2_000


def main() -> None:
    n = int(sys.argv[1])
    counts: dict[str, int] = {}
    for raw in sys.stdin.buffer:
        token, _, years = raw.partition(b"\t")
        word = token.decode("utf-8", "replace").lower()
        if not WORD.fullmatch(word):
            continue
        total = 0
        for entry in years.split(b"\t"):
            year, match_count, _ = entry.split(b",", 2)
            if DESDE <= int(year) <= HASTA:
                total += int(match_count)
        if total >= MINIMO:
            counts[word] = counts.get(word, 0) + total
    top = sorted(counts.items(), key=lambda kv: (-kv[1], kv[0]))[:n]
    if "--conteos" in sys.argv[2:]:
        sys.stdout.write("".join(f"{word}\t{count}\n" for word, count in top))
    else:
        sys.stdout.write("".join(f"{word}\n" for word, _ in top))


if __name__ == "__main__":
    main()
