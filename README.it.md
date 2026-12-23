# HandsOff

**Usa il computer a voce o scrivendo: HandsOff guarda lo schermo e clicca al posto tuo.**

[![Piattaforma](https://img.shields.io/badge/piattaforma-Windows%20%7C%20Linux%20%7C%20macOS-0078d4)](#installazione)
[![Rust](https://img.shields.io/badge/Rust-1.89%2B-dea584)](https://www.rust-lang.org/)
[![Versione](https://img.shields.io/badge/versione-0.4.0-orange)](Cargo.toml)
[![CI](https://github.com/iAlias/HandsOff/actions/workflows/ci.yml/badge.svg)](https://github.com/iAlias/HandsOff/actions/workflows/ci.yml)
[![Licenza](https://img.shields.io/badge/licenza-MIT%20OR%20Apache--2.0-green)](#licenza)

[![Buy me a coffee](https://ko-fi.com/img/githubbutton_sm.svg)](https://ko-fi.com/ialias)

🇬🇧 [Read in English](README.md)

Un solo binario nativo in Rust. Niente Electron, nessun account. Funziona con
qualsiasi modello (DeepSeek, Gemini Live, Ollama, ogni API compatibile con
OpenAI) e si collega a Claude Code, Codex o Cursor tramite MCP.

HandsOff è un fork di [DeskDive](https://github.com/lymvista/DeskDive). Punta su
Windows: **clicca i controlli per nome invece di indovinare i pixel**, e
prima di agire valuta che cosa premerebbe davvero quel clic.

> [!IMPORTANT]
> È un software giovane che muove il tuo mouse e scrive sulla tua tastiera.
> Inizia su un computer dove un clic sbagliato non fa danni, prova prima
> [`--dry-run`](#dry-run) e segui le sessioni.

---

## Indice

- [Cosa aggiunge HandsOff](#cosa-aggiunge-handsoff)
- [Installazione](#installazione)
- [Avvio rapido](#avvio-rapido)
- [Voce gratuita](#voce-gratuita)
- [Come funziona](#come-funziona)
- [Comandi istantanei](#comandi-istantanei)
- [Sicurezza](#sicurezza)
- [Dry run](#dry-run)
- [Uso dagli agenti di programmazione (MCP)](#uso-dagli-agenti-di-programmazione-mcp)
- [Limiti noti](#limiti-noti)
- [Sviluppo](#sviluppo)
- [Crediti](#crediti)
- [Licenza](#licenza)

---

## Cosa aggiunge HandsOff

Le prime cinque righe leggono l'albero UI Automation e la finestra delle
impostazioni è una finestra di Windows: sono per **Windows**. Il resto funziona
ovunque.

| Funzione | Cosa fa |
|---|---|
| **Clic per nome** | "Salva" o "campo Cerca" clicca il controllo vero della finestra in primo piano. Nessuna coordinata indovinata, nessuna chiamata in più al modello. |
| **Niente tentativi a caso** | Due controlli che si chiamano "Cerca"? Non clicca nulla: ottieni i candidati numerati, e "Cerca button" o `#3` ne scelgono uno. |
| **Nomi tolleranti** | Un refuso di una lettera ("Impostazoni") o un "con"/"la" saltato viene riconosciuto. Parole corte e numeri devono essere esatti, quindi "Turn on" non diventa mai "Turn off". |
| **Controlli numerati** | Gli agenti ricevono una lista `controls` con voci come `#1 button “Salva” (0.11,0.06)` e possono rispondere con il solo `#1`. |
| **Conferma contestuale** | "OK" dentro la finestra "Eliminare il file?" resta in attesa di **Confirm**, che il clic arrivi per nome, per punto o con Invio. |
| **Dry run** | Vedi cosa verrebbe cliccato e scritto. Non viene inviato nulla. |
| **Italiano** | Parole distruttive, comandi istantanei e `apri <url>`. |
| **Finestre per nome** | "Torna su Word" porta davanti la finestra già aperta, anche se è coperta o ridotta a icona. Se non c'è, apre il programma. |
| **Finestra delle impostazioni** | Doppio clic su `handsoff.exe`: chiavi API, scrivere o parlare, Claude Code, tutto in una finestra. Niente terminale. |
| **Voce gratuita** | Parli senza pagare Gemini: Parakeet trascrive sul tuo computer e DeepSeek capisce. Si scarica una volta, circa 420 MB. Resta in ascolto finché non chiudi la sessione. |
| **Pallina di stato** | Un pallino in alto sullo schermo e nient'altro: caldo mentre ascolta, freddo mentre lavora, fermo quando aspetta. Cliccalo per scrivere o per fermarlo. |

I campi password non vengono mai letti: si raccolgono solo nomi, ruoli,
posizioni e stato abilitato.

`handsoff.windows.toml` è un profilo pronto che abbina DeepSeek al clic per
nome. Tutto il resto viene da DeskDive: cattura e input locali veloci, HUD che
si clicca attraverso, stop immediato, conferma delle azioni, instradamento dei
modelli e server MCP.

## Installazione

**Non c'è ancora nessuna release pubblicata**, quindi si installa dai sorgenti.
Serve [Rust 1.89+](https://rustup.rs/) (su Windows, con i Visual Studio C++
build tools che rustup propone di installare).

```sh
cargo install --locked --git https://github.com/iAlias/HandsOff
```

Su Linux, per la voce serve `alsa-utils`; su macOS vanno concessi Registrazione
schermo e Accessibilità (vedi [docs/macos.md](docs/macos.md)). Wayland è una
funzionalità da abilitare in compilazione, vedi
[docs/wayland.md](docs/wayland.md).

Gli script in [`scripts/`](scripts) scaricano l'archivio di una release e ne
controllano lo SHA-256. Funzioneranno dalla prima release; nel frattempo quello
per Linux/macOS ripiega sulla compilazione con Cargo e quello per Windows si
ferma.

> [!NOTE]
> **Smart App Control** di Windows blocca i programmi non firmati, compresi
> quelli compilati da te (`os error 4551`). HandsOff non è ancora firmato con
> Authenticode.

## Avvio rapido

**Su Windows, fai doppio clic su `handsoff.exe`.** Si apre una finestra dove incolli
una chiave API e scegli come parlargli: scrivendo, a voce gratis su questo
computer, o a voce con Gemini Live. Lì puoi anche collegare Claude Code.
Non c'è niente da digitare in un terminale. **Avvia HandsOff** mostra poi un
pallino in alto sullo schermo. In modalità voce basta parlare. Per scrivere clicca
il pallino: si apre in una barra con la casella di testo e **Stop**, e torna un
pallino quando premi Invio. Chiudere la finestra termina la sessione. Se la tua
rete non raggiunge il modello, la finestra te lo dice appena premi Avvia.

![HandsOff sullo schermo: pronto, in ascolto, al lavoro, mentre scrivi, in attesa di Confirm, in pausa](docs/hud.png)

Da terminale, su qualsiasi sistema:

1. Controlla la configurazione. Non serve nessuna chiave.

   ```sh
   handsoff doctor
   ```

2. Salva la tua chiave in `~/.config/handsoff/env` (su Windows,
   `%USERPROFILE%\.config\handsoff\env`).

   ```text
   DEEPSEEK_API_KEY=sk-...
   ```

   Per la voce aggiungi anche `GEMINI_API_KEY=...`. Con la sola chiave Gemini
   anche le richieste scritte usano Gemini. Serve dove la rete blocca i siti di
   DeepSeek: la finestra delle impostazioni ti avvisa quando non riesce a
   raggiungerne uno.

3. Avvialo.

   ```sh
   # Richieste scritte con DeepSeek, o con Gemini se è l'unica chiave
   # (su Windows il clic per nome è già attivo)
   handsoff run --text-only

   # Voce e schermo (usa Gemini Live se c'è GEMINI_API_KEY)
   handsoff run
   ```

**"Paused — you have control"** compare quando scrivi i comandi o parli con Gemini
Live, e ha due cause. Hai toccato il mouse o la tastiera mentre lavorava, e la
pausa è voluta: premi Resume. Oppure il modello ha dato errore, e il motivo è
scritto subito prima: `HTTP 401` o "check the API key" è una chiave che il
fornitore rifiuta, "out of credit" è un account senza credito (Gemini Live e
DeepSeek si pagano in anticipo), "cannot be reached" è una rete che blocca il
fornitore: accendi la VPN, o spegnila. Nella finestra delle impostazioni il motivo
compare nel riquadro del registro, e la finestra torna in primo piano se era
ridotta a icona. Con la [voce gratuita](#voce-gratuita) la sessione non va in
pausa: dice il motivo e continua ad ascoltare.

Per scegliere un modello preciso, scarica
[`handsoff.windows.toml`](handsoff.windows.toml), metti il suo id API in
`model =` e avvia con
`handsoff run --text-only --config handsoff.windows.toml`.

## Voce gratuita

**Parlo, gratis** nella finestra delle impostazioni richiede solo la chiave
DeepSeek. La prima volta che premi Avvia scarica il programma di whisper.cpp
(9 MB, dalla sua release su GitHub) e il modello Parakeet di NVIDIA (416 MB, da
Hugging Face) in `~/.config/handsoff/voice`. Prima che giri qualcosa, entrambi
vengono confrontati con uno SHA-256 scritto nel programma, e un file che non
corrisponde viene cancellato. Non c'è nessun server: il programma legge una frase
alla volta e finisce con la sessione. La tua voce resta sul computer: a DeepSeek
arriva il testo, come per i comandi scritti.

**La sessione ascolta finché non la chiudi.** Un errore, un microfono scollegato o
una mano sul mouse non la rendono sorda: dice che cosa è successo e continua.

| Dici | Succede |
|---|---|
| `fermati`, `basta`, `lascia stare` | Lascia perdere quello che sta facendo. `stop` e `annulla` fanno lo stesso mentre lavora. |
| `confermo`, `sì` | Esegue l'azione per cui ti ha chiesto conferma, se la finestra e il controllo sono ancora quelli. |
| `no`, `annulla`, o un'altra richiesta | Non la esegue. |
| "Vai su…" e una pausa | Aspetta il resto della frase. |
| "Apri YouTube", poi "e cerca Ligabue" | Una richiesta sola, se ancora non aveva iniziato. |

Finché sta pensando puoi usare mouse e tastiera. Se li tocchi quando ha già
iniziato ad agire si ferma, lo scrive nel registro e torna ad ascoltare. Colpi e
ronzii vengono scartati, e un suono che non è fatto di parole non interrompe il
lavoro in corso. Un sito o un nome sentito male lo corregge DeepSeek dal suono:
"fatto cotidiano punto it" apre comunque `ilfattoquotidiano.it`. Le risposte le
legge ad alta voce la voce di Windows nella tua lingua. Il microfono è spento
mentre la risposta suona e per mezzo secondo dopo, così HandsOff non scambia la
propria voce per un comando.

> [!NOTE]
> Non c'è una parola di attivazione: finché la sessione è aperta, qualunque frase
> detta nella stanza è un comando, anche quella di un'altra persona o della TV.

Ascolta la lingua di Windows, italiano o inglese. Parakeet capisce 25 lingue
europee: per un'altra scrivi `language = "es"`, o `auto`, in
`~/.config/handsoff/settings.toml`. Per le lingue che non conosce, o da terminale,
collega la sessione a qualsiasi trascrittore compatibile con OpenAI, per esempio
il server di whisper.cpp:
`HANDSOFF_STT_ENDPOINT=http://127.0.0.1:8080/v1 handsoff run`.

## Come funziona

```mermaid
flowchart LR
    A[voce / testo / MCP] --> B[cervello: qualsiasi LLM]
    B --> C{bersaglio}
    C -->|punto| D
    C -->|nome o #numero| U[UI Automation<br/>Windows] --> D
    C -->|nome non trovato nell'albero| V[modello di visione<br/>facoltativo] --> D
    D[controllo di sicurezza] -->|in attesa| H[Confirm nell'HUD] --> E
    D -->|consentito| E[mouse e tastiera]
    E --> F[verifica su una nuova schermata] --> B
```

- Il **cervello** decide la prossima azione in base allo schermo e alla tua
  richiesta.
- Il **motore** trasforma "clicca Salva" in una posizione. Se niente
  corrisponde e non c'è un modello di visione, lo dice. Non tira a indovinare.
- La **verifica** controlla che lo schermo sia cambiato come previsto prima del
  passo successivo.

## Comandi istantanei

Vengono eseguiti in locale, senza chiamare un modello. Schede, cronologia,
ricarica, seleziona tutto, cerca, inizio e fondo pagina e schermo intero valgono
solo con un browser in primo piano (Edge, Chrome, Firefox, Brave, Opera,
Vivaldi). Le frasi italiane vengono riconosciute anche se sentite un po' male:
"Scorin basso" è `scorri in basso`.

| Italiano | English |
|---|---|
| `scorri su` / `scorri giù` (anche con un numero: `scorri giù 5`), `scorri in basso` | `scroll up` / `scroll down` |
| `pagina su` / `pagina giù` | `page up` / `page down` |
| `vai in cima` / `vai in fondo` | `top of the page` / `bottom of the page` |
| `scheda successiva` / `scheda precedente` | `next tab` / `previous tab` |
| `nuova scheda` / `chiudi la scheda` / `riapri la scheda` | `new tab` / `close tab` / `reopen tab` |
| `indietro` / `avanti` | `back` / `forward` |
| `ricarica`, `aggiorna la pagina` | `reload` |
| `seleziona tutto` | `select all` |
| `cerca nella pagina` | `find` |
| `pulisci lo schermo` | `clear screen` |
| `apri https://…` | `open https://…` |
| `apri il browser` (quello predefinito) | `open the browser` |
| `metti a schermo intero` / `esci dallo schermo intero` | `full screen` / `exit full screen` |

## Sicurezza

- **Stop immediato**: tocca il mouse o la tastiera mentre agisce e HandsOff si
  ferma. Con la voce gratuita basta anche dire "fermati".
  Esc due volte, oppure il pallino e poi **Stop**, chiude la sessione, e il pallino
  sparisce dallo schermo. Esc due volte ferma tutte le sessioni di HandsOff, anche
  quelle di Claude Code.
- **Conferma prima del danno**: un'azione trattenuta aspetta un clic fisico su
  **Confirm** nell'HUD e viene scartata dopo 10 secondi. Con la voce gratuita vale
  anche un "confermo" detto al microfono, entro 20 secondi. Nessuna richiesta MCP e
  nessuna risposta di un modello può confermarla.

| Cosa viene trattenuto | Dove |
|---|---|
| La richiesta o l'etichetta del bersaglio dice elimina, invia, paga, pubblica, disinstalla, sovrascrivi… (o delete, send, pay, publish, uninstall, overwrite…) | Ovunque |
| È distruttivo il controllo sotto il punto cliccato, o quello a cui portano un nome o un `#numero` | Windows |
| Invio o Spazio su un controllo distruttivo che ha il focus | Windows |
| OK, Sì, Continua, Procedi… in una finestra il cui testo è distruttivo o dice che non si può annullare | Windows |

- **Cosa esce dal tuo computer**: le schermate e la tua richiesta vanno solo al
  modello che scegli. Con Ollama e la voce gratuita non esce nulla.

Il controllo riconosce delle parole. È una rete minima, non una garanzia: vedi
[Limiti noti](#limiti-noti).

## Dry run

```sh
handsoff --dry-run run --text-only
handsoff mcp --dry-run
```

Le azioni previste compaiono nell'HUD e su stderr, e non viene inviato nulla:

```text
dry run: Left click x1 at (801, 504) on button “Salva”
```

Del testo scritto si registra solo la lunghezza. Applicazioni e link non vengono
aperti: il tentativo viene scritto e il modello sa che non si è aperto nulla. Con
la finestra delle impostazioni, durante la prova la finestra resta visibile ed
elenca cosa avrebbe fatto. **Se HandsOff ti capisce ma non apre niente, controlla
che Prova non sia spuntata.**

## Uso dagli agenti di programmazione (MCP)

```sh
handsoff mcp --print-config
```

Poi aggiungilo a Claude Code (`.mcp.json`) o Cursor (`.cursor/mcp.json`):

```json
{ "mcpServers": { "handsoff": { "command": "/percorso/assoluto/handsoff", "args": ["mcp"] } } }
```

Su Windows `desktop_observe` restituisce, insieme alla schermata, la lista
numerata `controls` della finestra in primo piano, e `desktop_act` accetta `#3`
come query. Un numero viene rifiutato se quel controllo si è spostato o non c'è
più.

## Limiti noti

- Clic per nome, controlli numerati e le righe della tabella che guardano il
  controllo funzionano solo su Windows. Su Linux e macOS si valutano solo le
  parole della richiesta.
- Il controllo conosce parole inglesi e italiane. Un'icona senza nome, una
  domanda scritta in altro modo ("Sei proprio sicuro?") o un
  bersaglio che solo il modello di visione trova vengono valutati con meno
  informazioni.
- La finestra viene letta quando l'azione è richiesta. Se UI Automation fallisce
  o impiega più di 1,5 s, si valuta solo ciò che dice la richiesta.
- Il testo letto è quello di tutta la finestra in primo piano: un "OK" può
  essere trattenuto per una riga che non c'entra. In quel caso si sbaglia dalla
  parte della domanda.
- Una ricerca richiede da qualche decina a un paio di centinaia di millisecondi
  nelle applicazioni comuni, e su pagine web molto grandi può arrivare al limite
  di 1,5 s.
- La lista numerata viene data ai client MCP. Il cervello integrato di `run`
  vede i numeri solo quando un nome è ambiguo.
- La finestra delle impostazioni c'è solo su Windows. Altrove si usa la riga di
  comando.
- Le chiavi API restano in chiaro in `~/.config/handsoff/env`, protette solo dal
  tuo profilo utente, come prima. La finestra modifica quello stesso file.
- "Collega a Claude Code" esegue per te `claude mcp add --scope user`. Serve il
  comando `claude` e viene registrato il percorso di questo `handsoff.exe`: se lo
  sposti, collega di nuovo.
- La finestra è alta circa 640 pixel logici, quindi non entra in uno schermo
  1080p scalato oltre il 150%.
- La voce gratuita si attiva solo dalla finestra di Windows. Trascrive sulla
  CPU, e in una stanza rumorosa o con un comando di una parola può capire male.
  Tiene occupati circa 420 MB di memoria mentre ascolta.
- Il pallino non si può ancora trascinare: per abbassarlo c'è `--hud-top-offset`.
  Non segue il volume della voce.
- Non è ancora stato provato su molti computer reali. I binari non sono firmati
  con Authenticode.

In programma: clic per nome su Linux (AT-SPI) e macOS (AX), e ripetizione delle
operazioni già riuscite senza chiamare il modello.

## Sviluppo

```sh
cargo fmt --all --check
cargo clippy --locked --all-targets -- -D warnings
cargo test --locked
cargo deny check
```

La ricerca per nome è provata su alberi registrati da Esplora file, Edge,
Calcolatrice e Word (solo nomi, ruoli e posizioni) e con property test; nella CI
di Windows un test usa una vera finestra Win32. Ogni blocco `unsafe` spiega
perché è corretto.

Vedi [CONTRIBUTING.md](CONTRIBUTING.md), [docs/RELEASING.md](docs/RELEASING.md)
e [SECURITY.md](SECURITY.md). Un secondo maintainer per Windows è molto
benvenuto: vedi [GOVERNANCE.md](GOVERNANCE.md).

## Crediti

HandsOff è un fork di **[DeskDive](https://github.com/lymvista/DeskDive)**
(MIT OR Apache-2.0). La parte Windows con UI Automation, i controlli numerati e
il dry run riprendono idee da
**[Freefall](https://github.com/walidboulanouar/freefall)** (MIT). I crediti di
DeskDive (opendyv, open-skydive, OPENDIVE, Dexter) sono conservati in
[NOTICE](NOTICE). Né HandsOff né questi progetti contengono codice di OpenAI.

La voce gratuita usa **[whisper.cpp](https://github.com/ggml-org/whisper.cpp)** (MIT)
e **[Parakeet TDT 0.6b v3](https://huggingface.co/nvidia/parakeet-tdt-0.6b-v3)** di
NVIDIA (CC-BY-4.0), [convertito da ggml-org](https://huggingface.co/ggml-org/parakeet-GGUF).

## Licenza

[MIT](LICENSE-MIT) OR [Apache-2.0](LICENSE-APACHE), a tua scelta © 2026 iAlias
e i contributori di DeskDive.
