# myDive — Analisi di fattibilità

*17 dicembre 2026*

## 1. Obiettivo

Un assistente desktop che controlla il computer a voce o via testo (sul modello di OpenAI Skydive), ma:

- **indipendente dal modello**: Claude (API Anthropic), modelli locali via Ollama, e qualsiasi endpoint compatibile OpenAI (LM Studio, vLLM, OpenRouter…);
- **macOS per primo**, con un'architettura che renda il porting su Windows e Linux un lavoro di adattatori, non una riscrittura.

## 2. Cosa fa Skydive (riferimento)

Rilasciato il 14/12/2026 dentro l'app ChatGPT per macOS.

| Aspetto | Skydive |
|---|---|
| Input utente | Voce o testo, intercambiabili durante la sessione; avvio da sidebar, Dock o scorciatoia |
| Percezione | **Flusso video continuo** del desktop + audio in streaming (non un ciclo di screenshot) |
| Azioni | Click, digitazione, navigazione tra app; velocità del mouse regolabile |
| Overlay | Cerchia i target, mostra testo e grafica sopra lo schermo |
| Velocità | 17× (Default) / 26× (Fastest) più veloce del computer use precedente secondo OpenAI; OSWorld ~2 min/task contro ~11 min |
| Sicurezza | Il mouse dell'utente ha la precedenza; Esc×2 o pulsante per fermarlo; pausa di qualche secondo prima di inviare messaggi o cancellare file; classificatori in tempo reale |
| Disponibilità | Solo macOS, solo nell'app, **nessuna API/SDK** |

**Implicazione chiave:** il vantaggio di Skydive viene da un modello *proprietario* addestrato per lo streaming video a bassa latenza. Questo non si replica con Claude o Ollama. Il resto (UX, overlay, voce, permessi, sicurezza) si replica.

## 3. Verdetto

| Obiettivo | Fattibile? | Note |
|---|---|---|
| Agente voce/testo che vede lo schermo e agisce, su Mac | **Sì** | Tecnologia matura: computer use di Claude, modelli vision locali, API di accessibilità |
| Supporto multi-modello (Claude + Ollama + compatibili OpenAI) | **Sì** | Serve un livello di astrazione sul provider; i modelli locali danno risultati più deboli |
| Porting su Windows | **Sì, costo medio** | API equivalenti e ben supportate |
| Porting su Linux X11 | **Sì, costo medio** | |
| Porting su Linux Wayland | **Parziale / difficile** | Cattura dello schermo e input sintetico limitati dal modello di sicurezza (portal, libei) |
| Parità di velocità con Skydive | **No, non con i modelli attuali** | Realisticamente 1–5 s per passo contro i sub-secondi di Skydive. Si recupera parte del distacco con la percezione ibrida (§5) |

Conclusione: **progetto fattibile**, a patto di puntare su ciò che Skydive non offre (scelta del modello, privacy locale, multipiattaforma, open source) e non sulla velocità pura.

## 4. Il problema centrale: la velocità di percezione

Claude e i modelli Ollama non accettano un flusso video. Il ciclo classico è:

```
screenshot → modello (pianifica + individua coordinate) → azione → screenshot → …
```

Stime da verificare con lo spike:

- **Claude** (computer use): ~1.300 token per screenshot a 1280×800; 2–5 s per passo, dominati dalla latenza del modello.
- **Ollama in locale** (Qwen2.5-VL / Qwen3-VL 7B, Gemma 3, UI-TARS su Apple Silicon): da 2 a 10+ s per passo a seconda di modello, quantizzazione e RAM; precisione nell'individuare i click inferiore a Claude.

## 5. Strategie per ridurre il distacco

1. **Percezione ibrida (la leva principale).** Leggere l'albero di accessibilità (AX su macOS, UI Automation su Windows, AT-SPI su Linux) e passarlo al modello come testo: nomi dei pulsanti, campi, ruoli, coordinate. È più veloce, costa meno token e i click diventano esatti ("premi elemento #42"). Lo screenshot si usa solo quando l'albero è povero (canvas, giochi, app Electron mal etichettate). È l'approccio originale di Sky.
2. **Pianificatore + esecutore.** Un modello forte (Claude) pianifica più passi insieme; un modello piccolo e veloce, o la semplice ricerca nell'albero AX, li esegue. Si richiama il pianificatore solo se qualcosa diverge.
3. **Screenshot solo sui cambiamenti.** Si cattura solo dopo un'azione o quando i pixel cambiano oltre una soglia; si invia una versione ridotta o ritagliata.
4. **Streaming della risposta.** Si esegue la prima azione appena arriva, senza aspettare la risposta completa.
5. **Batch di azioni.** Un passo restituisce più azioni (click, digita, invio) quando l'esito è prevedibile.

## 6. Architettura proposta

```
┌─ UI (Tauri: webview) ─┐  ┌─ Server MCP (stdio) ─┐  ┌─ CLI ─────────┐
│ barra comandi·overlay │  │ Claude Code, app     │  │ script, eval  │
│ conferme·impostazioni │  │ Claude, altri client │  │               │
└──────────▲────────────┘  └──────────▲───────────┘  └──────▲────────┘
           │ eventi / comandi         │                     │
┌──────────┴──────────────────── Core (Rust) ──────────────┴──────────┐
│  Agent loop  ·  Policy di sicurezza  ·  Memoria sessione / log      │
│  Impostazioni: SQLite  ·  Segreti: portachiavi del sistema          │
│                                                                     │
│  trait LlmProvider   → Anthropic | Ollama | OpenRouter | OpenAI-c.  │
│  trait ScreenSource  → macOS ScreenCaptureKit | Win GraphicsCapture │
│                        | X11 / PipeWire                             │
│  trait InputDriver   → CGEvent | SendInput | XTest / libei          │
│  trait AxTree        → AXUIElement | UI Automation | AT-SPI         │
│  trait Voice         → STT (whisper.cpp / Apple Speech) + TTS       │
└─────────────────────────────────────────────────────────────────────┘
```

Il core non conosce né il sistema operativo né il modello: parla solo con i trait. Portare il progetto su una nuova piattaforma significa scrivere 3–4 adattatori. App, server MCP e CLI sono tre interfacce sullo stesso core: condividono provider, protezioni e log.

### Stack: confronto

| Opzione | Pro | Contro | Verdetto |
|---|---|---|---|
| **Tauri 2 + Rust** | Binari piccoli, crate multipiattaforma già pronti (`xcap`/`scap` per la cattura, `enigo` per l'input, `rdev`/global-shortcut per le scorciatoie), finestre trasparenti, buona firma su macOS | Rust ha una curva di apprendimento; le API di accessibilità vanno incapsulate per ogni OS | **Consigliato** |
| Electron + moduli nativi | Ecosistema JS, UI facile | ~150 MB, moduli nativi da compilare per ogni OS, consumi più alti | Alternativa |
| Python (pyautogui, mss, pynput) | Prototipo velocissimo, SDK Anthropic e Ollama ottimi | Packaging difficile; su macOS i permessi TCC finiscono a Terminale/Python; overlay scarso | **Solo per lo spike** |
| Swift nativo | Integrazione macOS migliore | Zero portabilità | Scartato |

### Livello provider

- **Anthropic**: Messages API con lo strumento *computer use* (screenshot + azioni con coordinate) e tool personalizzati (`click_element(id)`, `type`, `key`, `open_app`…) per la modalità AX.
- **Ollama**: `/api/chat` con immagini e tool calling (supportato da Qwen e Llama 3.x e successivi). Per individuare i click via immagine serve un modello specializzato (UI-TARS, Qwen-VL); per la modalità AX basta un buon modello solo testo.
- **OpenRouter**: provider di prima classe, per l'accesso a molti modelli con una sola chiave e per la residenza dei dati in UE (vedi sotto). Formato compatibile con OpenAI: usa lo schema JSON di azioni comune, come Ollama.
- **OpenAI-compatibile**: copre LM Studio, vLLM e Groq senza codice aggiuntivo.
- Un insieme di strumenti comune, tradotto per ciascun provider. Una capability matrix indica cosa supporta ogni provider (vision sì/no, tool sì/no, coordinate sì/no) e l'agent loop si adatta.

### Credenziali e impostazioni

- Chiavi API e token si inseriscono dall'app, non nei file di configurazione.
- **I segreti non vanno in SQLite**: un database finisce in chiaro su disco e nei backup. Vanno nella cassaforte del sistema operativo: Portachiavi su macOS, Gestione credenziali su Windows, Secret Service (GNOME Keyring / KWallet) su Linux. In Rust una sola libreria li copre tutti (`keyring`).
- **SQLite** per tutto il resto: provider e modello scelti, preferenze, regole delle app consentite, cronologia delle attività e log.
- Variabili d'ambiente solo come ripiego per sviluppo, test ed eval.

### Residenza dei dati in UE

Ogni passo invia uno screenshot di tutto lo schermo al modello: dove viene elaborato conta per il GDPR.

- **OpenRouter** (azienda statunitense) offre `eu.openrouter.ai`: le richieste vengono elaborate e instradate solo verso server in UE/SEE, Regno Unito e Svizzera. Limiti: solo piani Business/Enterprise, non tutti i modelli sono disponibili in regione, la residenza copre il contenuto delle richieste e non i dati dell'account. Disponibile un DPA con clausole contrattuali standard e un'appendice per l'elaborazione solo in UE, da richiedere per iscritto.
- **Alternative**: Mistral (azienda francese, hosting in UE); Claude tramite AWS Bedrock o Google Vertex in una regione europea; modelli locali via Ollama, l'unica opzione in cui gli screenshot non lasciano il computer.
- L'app mostra per ogni provider dove vengono elaborati i dati e permette di limitarsi ai provider in UE. La conformità resta una valutazione di chi usa l'app (il titolare del trattamento): myDive dà gli strumenti, non la garanzia.

### myDive come server MCP

myDive espone le sue funzioni via MCP, così Claude Code, l'app Claude e altri client MCP possono usarlo. Due modalità:

- **Occhi e mani**: strumenti a basso livello (`screenshot`, `click`, `type`, `key`, `open_app`, `ax_tree`, `click_element`). Ragiona il modello del client; myDive esegue applicando le sue protezioni.
- **Delegato**: un solo strumento, `do_task(obiettivo)`. myDive esegue l'intero ciclo con un modello veloce ed economico e restituisce un riepilogo con l'esito verificato. Il client non riempie il suo contesto di screenshot.

Note:
- Claude Code e l'app Claude hanno già un computer use proprio. Il valore di myDive come MCP: open source, multipiattaforma, qualsiasi modello, e il delegato economico.
- Le protezioni restano lato myDive: l'app del client MCP conta come "app ospite" (niente tasti inviati lì), le azioni rischiose chiedono conferma all'utente tramite MCP elicitation, il movimento del mouse interrompe.
- Rust: SDK MCP ufficiale (`rmcp`), trasporto stdio.

### Voce

- STT: **whisper.cpp** (locale, multipiattaforma, ottimo su Metal) oppure Apple Speech su Mac; VAD con Silero.
- TTS: `AVSpeechSynthesizer`/`say` su macOS, oppure **Piper** o **Kokoro** in locale e multipiattaforma.
- Push-to-talk tramite scorciatoia globale come prima versione; l'ascolto continuo arriva dopo.

## 7. Matrice di portabilità

| Funzione | macOS | Windows | Linux X11 | Linux Wayland |
|---|---|---|---|---|
| Cattura schermo | ScreenCaptureKit ✅ | Graphics Capture / DXGI ✅ | XShm ✅ | PipeWire + portal ⚠️ (richiede consenso a ogni sessione) |
| Input sintetico | CGEvent ✅ (permesso Accessibilità) | SendInput ✅ (UIPI blocca le app elevate) | XTest ✅ | libei / uinput ⚠️ |
| Albero accessibilità | AXUIElement ✅ | UI Automation ✅ (il più ricco) | AT-SPI ⚠️ (qualità variabile) | AT-SPI ⚠️ |
| Overlay click-through | ✅ | ✅ | ✅ | ⚠️ dipende dal compositor |
| Scorciatoia globale | ✅ | ✅ | ✅ | ⚠️ portal GlobalShortcuts |

## 8. Rischi

| Rischio | Impatto | Mitigazione |
|---|---|---|
| Latenza percepita come lenta | Alto | Percezione ibrida AX, streaming, batch; mostrare in tempo reale cosa sta facendo |
| Modelli locali poco precisi nei click | Medio | Modalità AX-first; modelli UI-grounding dedicati; fallback a Claude |
| **Prompt injection dallo schermo** (pagine web o email con istruzioni nascoste) | **Alto** | Il testo letto dallo schermo è sempre "dato" e mai "istruzione"; conferma obbligatoria per azioni irreversibili (invio, cancellazione, pagamenti); allowlist delle app |
| Azioni distruttive | Alto | Pausa con conferma (come Skydive), Esc×2 come kill switch, il movimento del mouse dell'utente interrompe l'agente, log di ogni azione |
| Permessi macOS (TCC) persi a ogni build | Medio | Firmare con un Developer ID fin dall'inizio (Apple Developer Program, 99 $/anno) e notarizzare |
| Wayland | Medio | X11/XWayland come prima versione Linux; Wayland come obiettivo successivo |
| Costi API Claude | Basso–medio | AX-first riduce i token; prompt caching; Ollama per i task semplici |
| Privacy (screenshot inviati al cloud) | Medio | Modalità "solo locale" con Ollama; nessuna persistenza delle immagini; indicatore visibile |

## 9. Roadmap indicativa

| Fase | Contenuto | Esito atteso |
|---|---|---|
| **0. Spike** (1–2 settimane) | Script Python su Mac: screenshot → Claude computer use → azione; poi lo stesso con Ollama + Qwen-VL. Misura di latenza e successo su 10 task di prova | Numeri reali al posto delle stime del §4; decisione go/no-go |
| **1. MVP macOS** (prima versione 18/12/2026, manca Anthropic) | Tauri + core Rust, trait provider (Anthropic + Ollama + OpenRouter), impostazioni in SQLite e chiavi nel Portachiavi, cattura + input, comandi via testo, kill switch e conferme | App firmata e utilizzabile |
| **1b. Server MCP** | Interfaccia MCP sul core: strumenti "occhi e mani" e `do_task` | myDive usabile da Claude Code e dall'app Claude |
| **2. Percezione ibrida** | Albero AX, tool `click_element`, screenshot solo sui cambiamenti | Latenza dimezzata o meglio, click più precisi |
| **3. Voce + overlay** | whisper.cpp, TTS, overlay che evidenzia i target, push-to-talk | UX vicina a Skydive |
| **4. Windows** | Adattatori Graphics Capture, SendInput, UI Automation | |
| **5. Linux** | Prima X11, poi Wayland via portal | |

## 10. Decisioni aperte

1. ~~Stack definitivo: Tauri + Rust o Electron?~~ Deciso: **Tauri 2 + core Rust**. Primo MVP macOS il 18/12/2026 (core, adattatore macOS, CLI, app con HUD e kill switch): 16/16 sulla suite difficile senza suggerimenti; risultati in `docs/experiments.md` §18–19.
2. ~~Lo spike va fatto in Python o direttamente in Rust?~~ Deciso: Python (fatto, vedi `docs/experiments.md`).
3. ~~Licenza: open source fin dall'inizio?~~ Deciso: sì, progetto open source in inglese.
4. ~~Quali modelli Ollama testare?~~ I modelli locali da 12B sul Mac (18 GB) sono troppo lenti e imprecisi; i modelli cloud via Ollama (glm-5.4, deepseek-v4.1-flash, kimi-k3) funzionano. Risultati in `docs/experiments.md`.
5. Deciso: chiavi nel portachiavi del sistema, impostazioni in SQLite, nessun segreto nei file di configurazione.
6. Deciso: OpenRouter come provider, con opzione di residenza in UE.
7. Deciso: server MCP come terza interfaccia. Aperto: in quale fase (subito dopo l'MVP o dopo la percezione ibrida)?
8. Richiesta del 18/12/2026, da fare più avanti: provider nativi per i modelli più diffusi, cioè OpenAI, Google Gemini e Anthropic, più eventuali altri (Mistral, DeepSeek, xAI). Oggi si raggiungono solo tramite OpenRouter o un server compatibile OpenAI. Un adattatore nativo serve quando un'API ha funzioni proprie per il computer use (Gemini Computer Use, il tool computer di Anthropic, OpenAI Responses) o quando l'utente ha già una chiave del fornitore. Ogni nuovo provider va misurato sulla suite held-out prima di raccomandarlo.

## Fonti

- [OpenAI — Meet Skydive](https://openai.com/index/meet-skydive/)
- [TechCrunch — OpenAI's Skydive offers high-speed voice-controlled computer use](https://techcrunch.com/2026/12/14/openais-skydive-offers-high-speed-voice-controlled-computer-use/)
- [OpenAI acquisisce Software Applications Inc. (Sky)](https://openai.com/index/openai-acquires-software-applications-incorporated/)
- [TechCrunch — OpenAI buys Sky](https://techcrunch.com/2025/10/23/openai-buys-sky-an-ai-interface-for-mac/)
- [OpenRouter — In-Region Routing](https://openrouter.ai/docs/guides/features/in-region-routing)
- [OpenRouter — modelli disponibili su eu.openrouter.ai](https://openrouter.ai/business/eu)
- [OpenRouter — Sovereign AI](https://openrouter.ai/docs/guides/features/sovereign-ai)
