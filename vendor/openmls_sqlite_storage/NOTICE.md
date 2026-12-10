# Copia locale di openmls_sqlite_storage 0.3.0

Questa cartella contiene il codice di [`openmls_sqlite_storage`](https://github.com/openmls/openmls/tree/main/sqlite_storage)
versione 0.3.0, così com'è pubblicato su crates.io (commit `3a3e35de3feeca8f6605143c464d5452ae584d43`
del repository OpenMLS). I file in `src/`, `migrations/` e `tests/` sono identici all'originale.

**Cosa cambia rispetto all'originale:** solo `Cargo.toml`, dove `rusqlite` passa da 0.37 a 0.41 e
`refinery` da 0.9 a 0.10. Sono le stesse versioni scelte dagli autori per la 0.4.0, non ancora stabile.

**Perché esiste:** da `rusqlite` 0.38 SQLite si compila anche per il browser (WebAssembly), cosa che serve
a Trillo sul telefono (ADR 013). La 0.3.0 originale blocca tutto il progetto su `rusqlite` 0.37.

**Quando toglierla:** quando OpenMLS pubblica `openmls` 0.10 e `openmls_sqlite_storage` 0.4 stabili. A quel
punto si torna alla dipendenza da crates.io e si cancella questa cartella. Lo schema del database è lo stesso
(le migrazioni proseguono da qui).

## Licenza

Il codice è degli autori di OpenMLS ed è distribuito con licenza MIT:

> Copyright (c) OpenMLS Authors
>
> Permission is hereby granted, free of charge, to any person obtaining a copy of this software and associated
> documentation files (the "Software"), to deal in the Software without restriction, including without limitation
> the rights to use, copy, modify, merge, publish, distribute, sublicense, and/or sell copies of the Software, and
> to permit persons to whom the Software is furnished to do so, subject to the following conditions:
>
> The above copyright notice and this permission notice shall be included in all copies or substantial portions of
> the Software.
>
> THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR IMPLIED, INCLUDING BUT NOT LIMITED TO
> THE WARRANTIES OF MERCHANTABILITY, FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
> AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER LIABILITY, WHETHER IN AN ACTION OF
> CONTRACT, TORT OR OTHERWISE, ARISING FROM, OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS
> IN THE SOFTWARE.
