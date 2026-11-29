# CtrlDisagio — documentazione tecnica completa

Come funziona il progetto, la logica che c'è dietro ogni scelta e il
riferimento al codice, modulo per modulo. Per l'uso pratico vedi `GUIDA.md`.

---

## Indice

1. [Che cos'è e come funziona a livello di sistema](#1-che-cosè-e-come-funziona-a-livello-di-sistema)
2. [Architettura generale](#2-architettura-generale)
3. [device.rs — identificazione della tastiera](#3-devicers--identificazione-della-tastiera)
4. [input.rs — intercettazione con EVIOCGRAB](#4-inputrs--intercettazione-con-eviocgrab)
5. [output.rs — la tastiera virtuale uinput](#5-outputrs--la-tastiera-virtuale-uinput)
6. [mapper.rs — il motore di rimappatura](#6-mapperrs--il-motore-di-rimappatura)
7. [state.rs — lo stato condiviso](#7-staters--lo-stato-condiviso)
8. [config.rs — configurazione TOML, validazione, profili](#8-configrs--configurazione-toml-validazione-profili)
9. [main.rs — ciclo di vita, segnali, IPC, emergenza](#9-mainrs--ciclo-di-vita-segnali-ipc-emergenza)
10. [ctrldisagio-gui.rs — la GUI](#10-ctrldisagio-guirs--la-gui)
11. [Permessi, udev e systemd](#11-permessi-udev-e-systemd)
12. [Affidabilità: cosa succede quando va storto](#12-affidabilità-cosa-succede-quando-va-storto)
13. [Test](#13-test)
14. [Limiti noti ed estensioni future](#14-limiti-noti-ed-estensioni-future)

---

## 1. Che cos'è e come funziona a livello di sistema

CtrlDisagio è un remapper di tastiere per Linux: prende **una sola tastiera**
a scelta (es. la G915), intercetta i suoi tasti e li reinietta nel sistema
come tasti diversi, senza toccare le altre tastiere collegate (es. la MonsGeek).

### Come Linux vede una tastiera

```
hardware (G915, MonsGeek…)
   │  USB / Bluetooth
   ▼
driver kernel (hid-generic)
   │  crea i nodi evdev
   ▼
/dev/input/eventN          ◄── numerazione volatile: cambia a ogni riavvio
/dev/input/by-id/…-event-kbd  ◄── symlink persistenti (usati da CtrlDisagio)
   │
   ▼
compositore grafico (X11 / Wayland) ──► applicazioni
```

Ogni nodo `/dev/input/eventN` è un dispositivo **evdev**: una coda di eventi
kernel. Un evento è la tupla `(tipo, codice, valore)`; per i tasti è
`EV_KEY` + `KEY_xxx` + valore:

| valore | significato |
|---|---|
| `1` | pressione |
| `0` | rilascio |
| `2` | auto-repeat (il kernel ripete il tasto tenuto premuto) |

### I due meccanismi chiave

**EVIOCGRAB** — una chiamata ioctl che mette il nodo evdev in *grab esclusivo*:
il kernel smette di consegnare gli eventi di quella tastiera al compositore
grafico e li consegna **solo** al processo che ha fatto il grab.
Da quel momento la tastiera fisica è "muta" per il resto del sistema.

**uinput** — un modulo kernel che fa l'inverso: crea da zero un *dispositivo
di input virtuale*. Scrivendoci eventi `EV_KEY`, il sistema vede arrivare
input da una "tastiera" che in realtà è software.

### Lo schema di CtrlDisagio

```
tastiera fisica (G915)                    altra tastiera (MonsGeek)
        │ grab esclusivo                          │
        ▼                                         ▼ (intatta)
┌──────────────────┐
│ demone           │  legge eventi evdev
│ ctrldisagio      │  ──► mapper: tasto rimappato?  ──► sì: genera eventi virtuali
└────────┬─────────┘                             └─► no: reinoltra l'evento invariato
         │ scrive eventi EV_KEY
         ▼
   /dev/uinput ──► "ctrldisagio virtual keyboard"
         │
         ▼
   compositore grafico ──► applicazioni
```

Il punto cruciale: **con il grab attivo non c'è passthrough automatico**.
Ogni tasto non rimappato deve essere reinoltrato a mano nella tastiera
virtuale, altrimenti si perde (è il requisito 3 delle specifiche). Il
demone non ha alcuna via di mezzo: o tutto passa da lui, o nulla.

---

## 2. Architettura generale

Il crate produce **due binari** che condividono la stessa libreria:

```
CtrlDisagio/
├── Cargo.toml
├── config/default.toml            configurazione viva (letta da entrambi)
├── ctrldisagio.service            unità systemd (avvio automatico)
├── 99-ctrldisagio-virtual.rules   regola udev per i permessi del nodo virtuale
├── GUIDA.md                       guida all'uso
└── src/
    ├── lib.rs       espone i moduli condivisi
    ├── main.rs      BINARIO 1: demone (loop eventi, segnali, IPC)
    ├── device.rs    ricerca della tastiera tra i dispositivi evdev
    ├── input.rs     apertura + grab + lettura eventi
    ├── output.rs    tastiera virtuale uinput + emissione
    ├── mapper.rs    motore di rimappatura (3 profili + tasto switch)
    ├── state.rs     stato globale condiviso (tasti premuti, flag)
    ├── config.rs    parsing/validazione TOML, profili, retrocompatibilità
    ├── error.rs     tipi di errore (thiserror)
    └── bin/
        └── ctrldisagio-gui.rs   BINARIO 2: GUI (eframe/egui)
```

**Separazione demone/GUI.** Il demone gira come root (o nel gruppo `input`)
perché servono i permessi su `/dev/input/*` e `/dev/uinput`. La GUI gira
come utente normale, si apre solo quando serve, e i due processi comunicano
solo **attraverso il file di configurazione**: la GUI lo scrive, il demone
se ne accorda (polling sull'mtime del file) e si ricarica. Nessun IPC per
la configurazione = zero stato condiviso da sincronizzare.

**Dipendenze** (tutte funzionali, nessun esuberante):

| crate | ruolo |
|---|---|
| `evdev` | lettura evdev + creazione uinput (un'unica libreria per entrambi i lati) |
| `tokio` | richiesto dalla feature `tokio` di evdev (non usato direttamente) |
| `serde` + `toml` | deserializzazione della configurazione |
| `thiserror` | tipi di errore della lib |
| `anyhow` | errori contestualizzati nel binario del demone |
| `clap` | CLI (`--config`, `--list-devices`, `--test`, `--reload`) |
| `nix` | `fcntl` (fd non bloccante), `poll(2)` (loop event-driven) e gestori di segnale |
| `log` + `env_logger` | logging su journal |
| `eframe`/`egui` | la GUI (rendering GPU, funziona su X11 e Wayland) |

---

## 3. device.rs — identificazione della tastiera

**Problema da risolvere:** i nodi `event259` ecc. cambiano a ogni riavvio
(e "event259" era proprio il bug iniziale del progetto G915). Servono
percorsi stabili e una verifica che il dispositivo trovato sia davvero quello.

`DeviceInfo` rappresenta una candidata: `path`, `name` (nome letto dal
dispositivo stesso), `phys` (percorso fisico USB, es. `usb-0000:00:14.0-1.4/input0`).

**`list_all()`** scandisce due directory in ordine:
1. `/dev/input/by-id/` — solo i symlink che finiscono per `-event-kbd`
   (l'interfaccia tastiera vera, non la rotella del volume o i tasti multimediali);
2. `/dev/input/` — tutti i nodi `event*`.

Apre ogni nodo con `evdev::Device::open()` e ne legge nome e phys. Le liste
vengono deduplicate (by-id e by-path possono puntare allo stesso nodo).

**`find(cfg_device_path, cfg_device_name)`** — la strategia di ricerca, in
ordine di priorità:

1. **Percorso configurato esplicitamente** (`[device] path = "..."`):
   lo apre e *verifica* due cose prima di fidarsi:
   - il nome del dispositivo contiene quello configurato (confronto
     case-insensitive, `name_matches()`);
   - il dispositivo espone davvero tasti (`has_key_capability()`: esiste
     almeno un codice `EV_KEY`).
   Se una delle due fallisce → errore, non fallback silenzioso: meglio
   un errore esplicito che intercettare la tastiera sbagliata.
2. **Ricerca automatica**: prova prima i percorsi by-id (persistenti),
   poi il resto; ritorna la prima corrispondenza per nome con capability
   tastiera.

È il motivo per cui la MonsGeek non viene mai toccata: viene aperto *solo*
il nodo che corrisponde al nome configurato, e il grab viene fatto solo su
quello.

---

## 4. input.rs — intercettazione con EVIOCGRAB

`GrabbedKeyboard` incapsula la connessione viva alla tastiera fisica.

**Due modalità di apertura:**

- `open_observer()` — apre il nodo **senza grab**: usata da `--test` per
  *osservare* gli eventi lasciandoli fluire normalmente al sistema.
- `open()` — apertura vera: verifica la capability `EV_KEY` e chiama
  `device.grab()` (che è l'iocall EVIOCGRAB). Se il grab fallisce
  (es. "Device or resource busy" — un altro processo ha già il grab,
  come accadde in fase di test) l'errore viene riportato con chiarezza.

**Il dettaglio tecnico più importante:** `set_nonblocking()` imposta
`O_NONBLOCK` sul file descriptor con `fcntl`. Senza, `fetch_events()` sarebbe
bloccante e i segnali (SIGTERM, SIGHUP…) verrebbero gestiti solo al prossimo
tasto premuto — un demone che non si spegne finché non tocchi la tastiera è
inaccettabile. Con fd non bloccante, il loop principale può controllare i
flag di stato a ogni iterazione.

**`poll()`** svuota la coda degli eventi disponibili e ritorna un
`Vec<InputEvent>`; su `WouldBlock` (nessun evento) ritorna un vettore vuoto
invece di un errore — il "nessun dato" non è un errore.

**`release()`** chiama `ungrab()`: il kernel torna a consegnare gli eventi
della tastiera al compositore e la tastiera fisica si comporta di nuovo
normalmente. Viene chiamato a ogni arresto, a ogni cambio dispositivo e
prima di ogni disconnessione.

---

## 5. output.rs — la tastiera virtuale uinput

`VirtualKeyboard` crea il dispositivo virtuale:

```rust
let keys: AttributeSet<KeyCode> = (1u16..=0x2ff).map(KeyCode).collect();
```

Registra **tutti** i codici tastiera esistenti (1–0x2ff) più gli assi
relativi `REL_WHEEL`/`REL_HWHEEL`: così la tastiera virtuale è
funzionalmente equivalente a una reale e qualsiasi evento inoltrato
(inclusi tasti multimediali) viene accettato. Il nome registrato è
`ctrldisagio virtual keyboard` — è ciò su cui filtra la regola udev.

**Il problema dei permessi del nodo.** Quando il dispositivo virtuale viene
creato, udev gli assegna i permessi standard `0660 root:input`. Ma la GUI
(girante come utente normale) ha bisogno di *leggere* quel nodo per la
cattura evdev di fallback. Soluzione a due livelli:

1. `grant_node_permissions()` fa `chmod 0666` sul nodo **con tre tentativi
   ritardati** (0, 300, 1000 ms) e verifica rileggendo i permessi: udev può
   applicare le sue regole *dopo* la nostra chmod e ripristinare 660;
2. la regola `99-ctrldisagio-virtual.rules` (`MODE="0666"` per il nome
   `ctrldisagio virtual keyboard`) rende la cosa persistente e definitiva.

**Emissione.** `emit(&[InputEvent])` del crate evdev aggiunge
automaticamente `SYN_REPORT` al batch: un "premi Ctrl+A" è un singolo batch
`[CTRL down, A down, SYN]`. `emit_raw()` inoltra un evento singolo generico
(usato per EV_MSC, EV_LED e per il passthrough).

**`release_all(pressed)`** emette `value=0` per ogni codice ancora premuto.
È il tappo anti "tasti bloccati": chiamato all'arresto, in emergenza, al
ricaricamento della config e al cambio profilo.

**Limitazione nota (LED):** il builder uinput di evdev 0.13 non espone la
registrazione delle capability `EV_LED`, quindi il LED Caps/Num Lock della
tastiera fisica può non sincronizzarsi (gli eventi LED inoltrati vengono
scartati dal kernel). Documentato in §14; risolvibile solo con ioctl raw
unsafe o aggiornando la libreria.

---

## 6. mapper.rs — il motore di rimappatura

Il cuore logico del programma. Puro e testabile: niente I/O, solo trasformazione
di eventi. Riceve `(codice_tasto_fisico, valore)` e decide cosa fare.

### Risoluzione a tempo di caricamento

La config parla di nomi (`"KEY_F1"`); il motore lavora di codici. La traduzione
avviene **una sola volta** in `MapperProfile::build()` al caricamento (o al
ricaricamento): da lì in poi il percorso critico (pressione di un tasto) non
fa alcun parsing di stringhe. L'azione risolta è:

```rust
enum ResolvedAction {
    Combo(Vec<u16>),
    Sequence(Vec<Vec<u16>>),
    TapHold { tap: u16, hold: Vec<u16> },
    Disabled,
}
```

### La struttura

```rust
pub enum MappedEvents {
    Consume,                    // scarta l'evento (disabled, o gestito internamente)
    Passthrough(InputEvent),    // inoltra l'evento fisico originale
    Emit(Vec<InputEvent>),      // emette questi eventi virtuali
    ProfileSwitched(usize),     // il tasto switch ha cambiato profilo
}

pub struct TickOutcome {
    pub emit: Vec<InputEvent>,   // tap-hold maturati come "tenuta"
    pub emergency_toggle: bool,  // combo d'emergenza scattata
}

pub struct Mapper {
    profiles: [MapperProfile; 3],        // esattamente 3 profili
    active: usize,                        // profilo attivo (0..=2)
    pressed: HashMap<u16, Vec<u16>>,     // tasto fisico → tasti virtuali premuti
    pending_tap: HashMap<u16, PendingTapHold>,  // tap-hold in attesa di decisione
    shift_left / shift_right: Option<Instant>,  // per la combo d'emergenza
    emergency_latched: bool,
}
```

La tabella `pressed` è **la** struttura che garantisce il requisito
"nessun tasto bloccato": per ogni tasto fisico ricorda quali tasti virtuali
ha fatto scendere, così il rilascio fisico sa esattamente quali tasti
virtuali risalire, nell'ordine inverso.

### Il tasto switch (per profilo)

**Ogni profilo ha il proprio tasto di cambio**, con fallback: se il profilo
non ne definisce uno si usa quello globale (`[profiles].switch_key`).
Lo switch è gestito **prima di tutto il resto**, a prescindere dai mapping:

```rust
if profile.switch_key == Some(code) {          // quello del profilo ATTIVO
    if value == 1 {
        self.active = (self.active + 1) % 3;   // 1 → 2 → 3 → 1
        return MappedEvents::ProfileSwitched(self.active);
    }
    return MappedEvents::Consume;   // release e repeat del tasto switch: nulli
}
```

Nota la semantica: conta il tasto di switch **del profilo attivo** — puoi
usare F9 nel profilo 1 e F12 nel profilo 2, oppure lasciarlo disattivato
solo in uno. In fase di validazione la config avvisa (log) se un tasto
switch è anche mappato/disabilitato: in quel caso lo switch vince.

Al cambio profilo, `main.rs` chiama `release_all_tracked()` +
`virtual_kb.release_all()`: se stavi tenendo premuto un modificatore
virtuale al momento dello switch, viene risalito — niente modificatori
bloccati attraverso il cambio profilo.

### Pressione (`value == 1`)

Casi in ordine:

1. **`Combo(keys)`** → `combo_press()`: prima **tutti i modificatori**
   (ordinati per codice), poi i tasti normali. Il tracciamento in `pressed`
   avviene solo qui: la release fisica dovrà risalire gli stessi tasti in
   ordine inverso.
2. **`Sequence(steps)`** → alla pressione vengono emessi
   *press+release completi di ogni passo* in fila (Ctrl+A down/up, Ctrl+C
   down/up). Tracciato come vettore vuoto: il rilascio fisico non dovrà
   emettere nulla (vedi sotto).
3. **`TapHold { tap, hold }`** → nulla viene emesso: lo stato del tasto va
   in `pending_tap` e la decisione arriva o dal rilascio (tocco) o dal tick
   (tenuta) — vedi la sezione dedicata.
4. **`Disabled`** → `Consume` (l'evento sparisce).
5. **Nessun mapping**:
   - passthrough esplicito → `Passthrough(evento originale)`;
   - altrimenti → `Emit(stesso tasto)`. Nota la differenza: un tasto non
     configurato viene **riemesso** nella tastiera virtuale (con il grab
     attivo è l'unico modo per farlo arrivare alle applicazioni), non è un
     "passthrough" nel senso stretto.

### Tap-hold (tocco = tasto, tenuta = modificatore)

Meccanica in tre momenti, con `TAPPING_TERM = 200 ms`:

1. **pressione** → lo stato va in `pending_tap` con l'istante: nessun evento
   emesso (il tasto "aspetta di sapere cosa è");
2. **rilascio entro il term** → **TAP**: emette `down+up` del tasto `tap`
   in un unico batch;
3. **tenuta oltre il term** (o **permissive hold**) → **HOLD**: emette la
   combo `hold` (tipicamente un modificatore) e la traccia in `pressed`,
   così il rilascio fisico la risalirà.

Il "permissive hold" rende le rotazioni (rolls) fluide: se **un altro tasto
fisico viene premuto** mentre un tap-hold è pendente, il pendente viene
risolto *immediatamente* come tenuta. Così `CapsLock↓ → A↓` veloce produce
`Ctrl↓ A↓` (= Ctrl+A) anche se il term non è scaduto; mentre un tocco secco
di CapsLock (giù-su, niente in mezzo) produce ESC.

I tick del loop principale (`Mapper::tick()`, ogni ≤200 ms) risolvono i
pendenti maturati — così la tenuta funziona anche senza altri eventi.

### Combo d'emergenza fisica

Rete di sicurezza in-band: se **entrambi gli Shift fisici restano giù per
`EMERGENCY_HOLD` (2 s)**, il mapper ritorna `emergency_toggle` e il demone
attiva/disattiva la modalità emergenza (con notifica desktop). Dettagli:

- il conteggio parte dal **primo** dei due shift scesi, con latch
  anti-ri-trigger (va rilasciato almeno uno shift per riarmarla);
- la verifica gira nel `tick()`, quindi scatta anche senza altri eventi
  in arrivo;
- **se un profilo mappa uno degli Shift, la combo è disabilitata in quel
  profilo** (log d'avviso al caricamento): non si può avere lo stesso tasto
  che è sia modificatore mappato sia grilletto d'emergenza.

Serve quando una mappa sbagliata rende la tastiera inutilizzabile e non hai
modo di dare un segnale al processo.

### Auto-repeat (`value == 2`)

Il kernel ripete *il tasto fisico tenuto premuto*, non i tasti virtuali.
Il mapper traduce: per una combo, ripete **l'ultimo tasto della combo**
(dopo `Ctrl+A` down, ripetere `A` è semanticamente corretto: Ctrl è ancora
fisicamente/virtualmente giù). Le sequenze, i tap-hold e i disabilitati non
ripetono. I tasti non rimappati passano dritti.

### Rilascio (`value == 0`)

```rust
if let Some(pending) = self.pending_tap.remove(&code) {
    // TAP: emette down+up del tasto di tocco in un batch
} else if let Some(virtual_codes) = self.pressed.remove(&code) {
    // risale i tasti virtuali in ordine INVERSO alla pressione
    // (A up prima di CTRL up); vettore vuoto = sequenza: nulla
} else if action.is_some() {
    MappedEvents::Consume   // tasto già risolto o doppio rilascio: nulla
} else {
    Passthrough(rilascio fisico)
}
```

Questo è il punto che evita le tre classi di bug classiche dei remapper:

- **rilasci di tasti virtuali mai premuti** (es. la release fisica di un tasto
  con sequenza: press+release sono già avvenuti alla pressione — risalire di
  nuovo Ctrl+A produrrebbe "Ctrl+A fantasma");
- **rilasci mancanti** (l'ordine inverso garantisce che il modificatore venga
  risalito per ultimo);
- **tasti bloccati a valle** (combinato con `release_all_tracked()`, che a
  prescindere da tutto risale ciò che risulta giù).

### Ordine di press/rilascio delle combo

`combo_press()`: modificatori prima (sorted per codice), poi tasti normali.
`combo_release()`: l'ordine esatto inverso — normali prima, modificatori
dopo, ognuno sorted al contrario. Convenzione identica a quella dei driver
reali: l'ordine non è cosmetico, alcuni programmi distinguono
`Ctrl down → A down` da `A down → Ctrl down`.

### Ricaricamento a caldo

`replace_config()` sostituisce **solo** le tabelle dei profili e gli switch
key; *non* tocca `active`, `pressed` né i tap-hold pendenti. Il profilo che
stai usando resta lo stesso anche se la config cambia sotto i piedi, e
nessun tasto virtualmente premuto perde il proprio rilascio.
`release_all_tracked()` — oltre a risalire i tasti tracciati — dimentica i
tap-hold pendenti (non hanno emesso nulla, quindi non serve risalire nulla).

---

## 7. state.rs — lo stato condiviso

Stato globale minimale, protetto da `OnceLock<Mutex<…>>`:

```rust
pub struct SharedState {
    pub pressed_virtual: HashSet<u16>,   // tasti virtuali attualmente giù
    pub reload_requested: AtomicBool,    // da SIGHUP o IPC
    pub shutdown_requested: AtomicBool,  // da SIGINT/SIGTERM
}
```

Perché esiste dato che il loop eventi è a thread singolo? Perché **i gestori
di segnale e il thread IPC girano fuori dal loop**: un gestore di segnale in
Rust deve essere `async-signal-safe` (qui è una semplice scrittura atomica),
e il socket IPC vive in un proprio thread che può solo *richiedere* cose al
loop, mai toccare la tastiera o il mapper direttamente.

`track_virtual_press/release` aggiorna l'insieme dei tasti virtuali premuti:
è una seconda, indipendente visione dello stato che serve al percorso di
emergenza (`main.rs`).

---

## 8. config.rs — configurazione TOML, validazione, profili

### Il modello dati

```rust
pub enum Action {
    Combo(Vec<String>),          // 1..n tasti simultanei (1 solo = remap semplice)
    Sequence(Vec<Vec<String>>),  // n passi consecutivi
    TapHold { tap, hold },       // tocco breve = tap; tenuta = combo hold
    Disabled,                    // tasto morto
}

pub struct ProfileCfg {          // UN profilo
    pub name: String,
    pub mappings: HashMap<String, Action>,  // "KEY_F1" → azione
    pub disabled: HashSet<String>,
    pub passthrough: HashSet<String>,
    pub switch_key: String,      // tasto di switch di QUESTO profilo ("" = globale)
}

pub struct Config {
    pub device_name: String,
    pub device_path: String,
    pub switch_key: String,       // fallback per i profili senza switch proprio
    pub profiles: [ProfileCfg; 3],
}
```

Il tipo `[ProfileCfg; 3]` (array, non Vec) **rende impossibile** avere un
numero di profili diverso da 3: lo switch ciclico `(active+1) % 3` è
coerente per costruzione.

### Formato del file

```toml
[device]
name = ""        # vuoto = prima tastiera trovata
path = ""        # vuoto = ricerca automatica in by-id

[profiles]
switch_key = "KEY_F9"   # fallback: vale per i profili che non ne hanno uno

[profiles.0]
name = "Profilo 1"
switch_key = "KEY_F9"   # opzionale: può differire per profilo

[profiles.0.mappings]
KEY_F1.action = "combo"
KEY_F1.keys = ["KEY_LEFTCTRL", "KEY_A"]

KEY_CAPSLOCK.action = "tap_hold"
KEY_CAPSLOCK.tap = "KEY_ESC"            # tocco breve
KEY_CAPSLOCK.hold = ["KEY_LEFTCTRL"]    # tenuta oltre 200 ms

KEY_F4.action = "sequence"
KEY_F4.steps = [
  { keys = ["KEY_LEFTCTRL", "KEY_A"] },
  { keys = ["KEY_LEFTCTRL", "KEY_C"] },
]

KEY_F10.action = "disabled"

[profiles.0.disabled]
keys = []

[profiles.0.passthrough]
keys = []
```

Le quattro categorie sono **mutuamente esclusive per tasto**: un tasto o è
mappato, o è disabled, o è passthrough, o non ha nulla. `check_profile()`
rifiuta la config se un tasto compare in due categorie — l'ambiguità viene
uccisa alla fonte, non risolta a runtime con priorità arbitrarie.

### Retrocompatibilità (il formato "legacy")

Il vecchio formato (mappature top-level `[mappings]`, `[disabled]`,
`[passthrough]`, com'era la prima versione) viene **migrato in silenzio**
nel profilo 0, con regole di ereditarietà precise:
- senza nessuna sezione `[profiles.*]`: le sezioni top-level **sono** il
  profilo 0 (comportamento storico);
- con `[profiles]` ma senza `[profiles.0]`: il profilo 0 eredita comunque le
  sezioni legacy (config [mappings] + [profiles] non perde nulla);
- con `[profiles.0]` che ha già mappature proprie: non eredita nulla.

Così le config vecchie continuano a funzionare dopo l'aggiornamento, e le
config nuove non ereditano per sbaglio roba che non vogliono.

### Validazione (tutta all'ingresso)

Ogni nome di tasto — chiave di mapping, membri di combo, passi di sequenza,
disabled, passthrough, switch key — passa da `validate_key_name()`, che
prova `KeyCode::from_str(nome)`: **non esiste modo di scrivere in config un
tasto che evdev non riconosce**. Gli errori sono espliciti e puntuali
(`"KEY_PIPPO" non è un codice tasto evdev valido`).

In più:
- una combo deve avere almeno un tasto; una sequenza almeno un passo, e ogni
  passo almeno un tasto;
- `action = "sequence"` con `keys = [...]` (o il viceversa) è errore di
  forma, non fallback ambiguo.

**Politica di fallimento:** `load()` ritorna `Err` a valle di qualunque
problema; il chiamante (demone) in quel caso **conserva la config
precedente** e logga. All'avvio, con config assente/non valida, il demone
parte comunque **in passthrough puro** (config vuota = nessun mapping):
la tastiera funziona sempre, anche con un TOML rotto.

In più, dopo la validazione, `warn_switch_collisions()` logga un avviso per
ogni profilo in cui il tasto switch (effettivo) compare anche come mapping,
disabled o passthrough: lo switch vince sempre, ma l'utente viene avvisato.

`default_path()` risolve il percorso: variabile `CTRLDISAGIO_CONFIG` →
`config/default.toml` risalendo le cartelle dell'eseguibile (setup da repo)
→ `/etc/ctrldisagio/default.toml` (installazione via `install.sh`) → cwd.

### Serializzazione (lib, non GUI)

`config::to_toml(&cfg)` — vive nella libreria, non nella GUI — produce il
TOML esattamente nel formato sopra, con set e mapping ordinati. È l'inverso
di `parse` e c'è un test di **round-trip** che lo verifica: ogni modifica
alla config passa per lo stesso codice, sia che scriva la GUI sia che tu
scriva a mano.

---

## 9. main.rs — ciclo di vita, segnali, IPC, emergenza

### CLI

```
ctrldisagio [--config PATH] [--list-devices | --test | --reload]
```

- `--list-devices`: tabella percorso/nome/phys di tutti i nodi evdev.
- `--test`: apre il dispositivo *senza grab* (observer) e stampa
  `PRESS/RELEASE/REPEAT KEY_xxx code=0x… value=…`. È lo strumento con cui si
  è verificata la fase 1 del progetto (identificazione + lettura eventi).
- `--reload`: si connette al socket IPC dell'istanza attiva e manda `reload`.

### Il loop principale (`run()`)

**Event-driven**: il loop blocca su `poll(2)` sul fd evdev con timeout di
200 ms (`wait_readable()`, `LOOP_TIMEOUT_MS`). I segnali interrompono il
poll con EINTR → `wait_readable` ritorna false e il loop esegue i controlli.
A riposo il processo fa **~5 risvegli al secondo** (versione precedente:
~500 iterazioni attive al secondo con `sleep(2ms)` + `stat()` della config
a ogni giro). Iterazione tipo:

```
1. shutdown richiesto?            → esci (arresto pulito)
2. release d'emergenza richiesto? → risali tutti i tasti virtuali
3. poll(2) sul fd della tastiera (timeout 200ms; EINTR = segnale ricevuto)
4. se leggibile: poll() della coda → handle_event() per ogni evento
      Err         → tastiera disconnessa: release, release_all,
                    riconnessione con backoff 500ms → 2s (interrompibile)
5. mapper.tick(Instant::now()):
      - tap-hold pendenti maturati → emetti la "tenuta" + traccia
      - combo emergenza (entrambi gli Shift ≥ 2s) → toggle_emergency()
6. config cambiata?  (SIGHUP ∨ IPC ∨ mtime del file)
      sì: load; se valida → release_all, replace_config, cfg = new_cfg,
          EMERGENCY off, e se è cambiato il dispositivo → ungrab + regrab
      se NON valida → log errore, config precedente conservata
```

Il controllo mtime gira **solo a ogni risveglio** (eventi o timeout):
~1 `stat()` per batch di tasti premuti invece di 500 al secondo.

Tre meccanismi di ricaricamento (tutti convergono sullo stesso percorso):
**SIGHUP**, **IPC** (`ctrldisagio --reload`, socket `/tmp/ctrldisagio.sock`),
e **polling dell'mtime** del file — è quest'ultimo che rende il flusso
GUI→demone completamente automatico: la GUI salva, l'mtime cambia, il
demone si ricarica da solo. Al ricaricamento riuscito la config "corrente"
del loop viene **sostituita**: anche notifiche e riconnessione usano subito
i nuovi valori.

### handle_event() — la distribuzione

```
evento arrivo da poll()
│
├─ emergenza attiva?  ──► inoltra L'EVENTO GREZZO com'è (nessuna rimappatura)
│
├─ EV_KEY ──► mapper.process(code, value)
│                ├─ Consume        → nulla
│                ├─ Passthrough(e) → emit_raw(e)
│                ├─ Emit(vettore)  → UNA SOLA emit(&events): un write(2) per
│                │                    l'intera combo, un solo SYN_REPORT,
│                │                    ordine atomico verso il compositore
│                │                    + track_virtual_press/release in state
│                └─ ProfileSwitched(i) → release_all + log + notify-send
│
└─ EV_MSC / EV_LED / … → inoltrati invariati (raw)
```

Il batching (emit dell'intero vettore in una syscall) ha sostituito
l'emissione evento-per-evento: una combo da 6 tasti costa 1 `write(2)`
invece di 6. Il tracciamento press/release in `state` avviene *dopo*
l'emissione: lo stato riflette solo tasti realmente inviati.

### Segnali

| segnale | effetto |
|---|---|
| `SIGINT` / `SIGTERM` | arresto pulito: release_all + ungrab + rimozione socket |
| `SIGHUP` | ricaricamento configurazione |
| `SIGUSR1` | **modalità emergenza ON**: passthrough puro + risalita di tutti i tasti virtuali |
| `SIGUSR2` | emergenza OFF: tornano le mappe |

Oltre ai segnali c'è la **combo d'emergenza fisica**: entrambi gli Shift
tenuti per 2 secondi attivano/disattivano la stessa modalità (vedi §6) —
gestita nel tick del mapper, con notifica desktop. Se un profilo mappa gli
Shift, la combo è disattivata solo in quel profilo.

I gestori sono `extern "C" fn` che toccano solo atomics (async-signal-safe);
tutto il lavoro vero è fatto dal loop principale, che li consulta a ogni
iterazione. La modalità emergenza è il "panic button" richiesto dalle
specifiche: la tastiera torna fisicamente se stessa anche con il grab
attivo — utile proprio quando una mappa sbagliata ti impedisce di scrivere.

### Notifica del cambio profilo

`notify_profile()` esegue `notify-send "Profilo: <nome>"`. Dettaglio
non banale: il demone gira **come root** (systemd), fuori dalla sessione
grafica, quindi senza `DBUS_SESSION_BUS_ADDRESS` la notifica finirebbe nel
vuoto. La funzione cerca `/run/user/<uid>` (primo uid non-root) e imposta il
bus della sessione utente prima di lanciare il processo.

### IPC

Socket UNIX `/tmp/ctrldisagio.sock` su un thread dedicato: legge comandi
testuali (oggi solo `reload`, estendibile) e li traduce in flag di stato.
I permessi vengono impostati a **0660** subito dopo il bind: solo root (o il
gruppo assegnato) può chiedere un ricaricamento, non un utente qualsiasi.
Il socket viene rimosso all'arresto.

---

## 10. ctrldisagio-gui.rs — la GUI

~1200 righe di eframe/egui. Filosofia: **si apre solo quando serve** (RAM e
CPU ~zero quando chiusa), e non tocca mai i dispositivi in grab — il demone
è l'unico proprietario della tastiera fisica.

### Struttura dello stato

```rust
#[derive(Clone, PartialEq)]
enum CaptureMode {
    None,                                  // nessuna cattura
    Combo,                                 // combo completa (modificatori ok)
    SwitchKey,                             // tasto di switch: singolo, "pulito"
    TapHoldTap,                            // tap-hold fase 1: tasto del tocco
    TapHoldHold { tap: String },           // tap-hold fase 2: combo della tenuta
}

struct RemapperGui {
    cfg_path, cfg,          // config corrente (in memoria, salvata su richiesta)
    profile: usize,         // profilo in modifica (tab P1/P2/P3)
    selected: Option<String>,    // tasto cliccato sul layout
    capture: CaptureMode,        // cattura in corso e suo tipo
    graphic_open, graphic_mods, graphic_keys,  // finestrella "assegna graficamente"
    lang: Lang, layout: LayoutKind, theme: Theme,
    cached_devices: Vec<DeviceInfo>,   // menu tastiere: rescan ogni 2s
    devices: Vec<Device>,        // nodi evdev aperti in sola lettura (cattura)
    reverse_keys: HashMap<u16, String>,        // code → "KEY_NOME"
    ...
}
```

### Il layout disegnato

Due tabelle statiche di `KeyDef = (etichetta, nome_evdev, larghezza)`:

- **ISO** (default, layout ITA): ù = `KEY_BACKSLASH`, à = `KEY_APOSTROPHE`,
  ò = `KEY_SEMICOLON`, il tasto `<>` = `KEY_102ND` tra Shift sinistro e Z,
  Invio a L rovesciata (backslash sopra), la riga numeri con `'` e `ì`.
- **ANSI**: backslash sopra Invio, Invio largo 2.25u, niente `<>`, Shift
  sinistro largo.

La selezione ISO/ANSI cambia la tabella usata per il disegno *e* per la
finestrella di assegnazione grafica. La riga funzione (Esc + F1–F12) è una
riga orizzontale separata (fix del bug "F-tasti in verticale"). I tasti
extra (frecce, Ins, Canc, ecc.) sono cliccabili da una lista sotto il
layout, e `ALL_KEY_NAMES` (tabella statica di ~150 nomi) fornisce la mappa
inversa `code → nome` — necessaria perché evdev 0.13 non offre un lookup
inverso.

### Le due vie di cattura (il workaround risolutivo)

La cattura "premi la combo da assegnare" ha avuto problemi reali sul sistema
dell'utente (la tastiera rimappata non si vede più come input grezzo). La
soluzione è **doppia**, instradata da un unico stato `CaptureMode`:

1. **`poll_window_capture()`** — via primaria: legge gli eventi *della
   finestra egui stessa* (`ctx.input()`), cioè la **tastiera di sistema**
   (la MonsGeek). Zero permessi, funziona sempre. Escape annulla. Per lo
   switch e la fase "tocco" del tap-hold accetta solo tasti singoli senza
   modificatori.
2. **`poll_capture()`** — via di fallback (solo per combo e fase "tenuta"):
   apre in sola lettura tutti i `/dev/input/event*` (fd non bloccanti),
   ri-scansiona ogni 2 s, traccia i modificatori tenuti e cattura la combo
   alla pressione di un tasto qualsiasi. Ignora i code ≥ 0x100. Serve il
   gruppo `input` (o root) per leggere i nodi.

La via 1 è quella che ha risolto il bug dell'utente; la 2 resta per
completezza.

### Assegnazione grafica (la finestrella)

`show_graphic_window()`: disegna una **seconda mini-tastiera** (stesso
layout ISO/ANSI, stesso codice di rendering). La semantica dei click:

- un **modificatore** (Ctrl/Shift/Alt/Win, sinistro o destro) è un *toggle*:
  si accende/spegne e resta attivo (verde). I destri vengono normalizzati ai
  sinistri (`normalize_modifier()`) per produrre combo pulite;
- un **tasto normale** si aggiunge alla combo (evidenziato); un secondo
  click lo toglie;
- **Applica** con zero tasti selezionati = rimuove l'assegnazione;
  altrimenti `apply_combo()` scrive `Action::Combo` nel profilo corrente.

`toggle_or_push()` implementa la semantica; l'anteprima in basso mostra la
combo risultante prima di applicarla.

### Temi, lingua, layout

- **6 temi** (`Theme`): Scuro, Chiaro, Cyberpunk, Hacker (verde su nero),
  Oceano (chiaro azzurro), Dracula. Ogni tema definisce `panel_fill`,
  colori di selezione/hover e una palette `KeyColors` per i cinque stati dei
  tasti: base, rimappato (blu), disabilitato (rosso), passthrough (verde),
  selezionato (ambra).
- **i18n**: la funzione `t(lang, key)` con traduzioni IT/EN inline; la lingua
  di partenza è dedotta da `$LANG`.
- Le modifiche della GUI agiscono **sempre sul profilo selezionato** dalle
  tab (`p()` / `p_mut()` sono gli accessori); il tasto switch è ora
  **per profilo** (campo `switch_key` del profilo in modifica).

### Prestazioni della GUI

Due ottimizzazioni misurabili:
- **elenco dispositivi cache**: prima `list_all()` veniva chiamato *a ogni
  frame* (~15 nodi aperti × 60 fps ≈ 900 open+ioctl/s); ora c'è una cache
  con rescan ogni 2 s (`cached_devices`);
- **repaint adattivo**: 16 ms durante catture e finestrella, 200 ms a
  riposo (egui ridisegna comunque su qualunque input).

### Salvataggio

`save_config()` usa `config::to_toml()` della libreria, crea un backup
`default.toml.bak` del file precedente e scrive **atomicamente**: prima su
`default.toml.tmp`, poi `rename()`. Un crash a metà scrittura non può
corrompere il TOML (o c'è la vecchia versione, o c'è quella nuova). La GUI
non fa alcuna magia per notificare il demone: *scrive il file*, e
l'mtime-polling del demone fa il resto.

---

## 11. Permessi, udev e systemd

**Chi ha bisogno di cosa:**

| operazione | permesso richiesto |
|---|---|
| aprire `/dev/input/event*` in lettura | gruppo `input` (o root) |
| `EVIOCGRAB` sul nodo fisico | idem |
| creare il dispositivo su `/dev/uinput` | gruppo `input` (o root) |

**Il demone** gira come root via systemd (via più semplice e affidabile;
in alternativa: `sudo usermod -aG input "$USER"` e riloggarsi).

**La GUI** gira come utente normale. Le sue necessità:
- leggere la config e scriverla (file utente: ok);
- leggere il nodo della **tastiera virtuale** per il fallback di cattura →
  ecco perché il demone chmod-a 0666 il proprio nodo uinput e perché esiste
  la regola udev:

```udev
# 99-ctrldisagio-virtual.rules
SUBSYSTEM=="input", ATTRS{name}=="ctrldisagio virtual keyboard", MODE="0666"
```

installazione: `sudo cp 99-ctrldisagio-virtual.rules /etc/udev/rules.d/ && sudo udevadm control --reload-rules`.

**ctrldisagio.service**: `Type=simple`, `User=root`, `Restart=always` con
`RestartSec=3` (se il demone crasha, si riagancia da solo in 3 secondi),
`KillSignal=SIGTERM` (per ricevere l'arresto pulito che risale i tasti e
rilascia il grab), `StartLimitIntervalSec=0` (niente throttling dei restart),
log su journal (`journalctl -u ctrldisagio`).

**Installazione assistita** (`install.sh`): build release, binari in
`/usr/local/bin`, regola udev, config in `/etc/ctrldisagio/` (non sovrascrive
una config esistente), unit systemd generata con i percorsi corretti (niente
path hardcoded come nella versione iniziale). `default_path()` trova
automaticamente `/etc/ctrldisagio/default.toml` quando i binari sono
installati fuori dal repo.

**CI** (`.github/workflows/ci.yml`): a ogni push/PR, `cargo test` +
`cargo clippy -- -D warnings`.

---

## 12. Affidabilità: cosa succede quando va storto

| scenario | comportamento |
|---|---|
| config non valida all'avvio | demone parte comunque, **passthrough puro**; la tastiera funziona |
| config rotta a caldo | ricaricamento rifiutato, config precedente resta attiva |
| crash a metà scrittura della config | la GUI scrive su file temporaneo + rename atomico: il TOML non si corrompe |
| tastiera staccata | grab rilasciato, tasti virtuali risaliti, retry con backoff 500ms→2s (stat del percorso prima di find(): riconnessione leggera), regrab al ritorno |
| cambio dispositivo in config | ungrab + regrab sul nuovo nodo |
| arresto (SIGINT/SIGTERM) | release_all + ungrab: nessun tasto bloccato, tastiera ripristinata |
| mappa sbagliata incespica tutto | `kill -USR1` **oppure entrambi gli Shift tenuti 2s** → passthrough totale immediato |
| crash del processo | kernel rilascia da solo il grab e distrugge il device uinput alla chiusura del fd: la tastiera fisica torna a livellare direttamente |
| udev ripristina i permessi del nodo virtuale | triple-retry chmod + regola udev permanente |
| reload | la config "corrente" del loop viene aggiornata: notifiche e riconnessione usano subito i nuovi valori |

---

## 13. Test

`cargo test` — 23 test, tutti sul codice puro (config + mapper), niente
hardware richiesto. Il mapper lavora con tempo iniettabile
(`process_at`/`tick_at` con `Instant` passato come argomento): i test di
tap-hold ed emergenza sono deterministici, non aspettano davvero 200 ms.

**config.rs (9):**
- `parse_full_config` — combo, remap singolo, sequenza, disabled, liste
  legacy;
- `parse_profiles_and_switch_key` — nuovo formato, switch key, regole di
  ereditarietà legacy→profilo 0;
- `parse_tap_hold` / `reject_tap_hold_missing_hold` — azione tap-hold;
- `per_profile_switch_key_with_global_fallback` — switch proprio vs globale;
- `toml_round_trip` — `to_toml` → `parse` restituisce la config equivalente;
- `reject_invalid_key` — nomi di tasto inventati;
- `reject_conflicting_categories` — mappato + disabled insieme;
- `reject_sequence_without_keys` — sequenza vuota.

**mapper.rs (14):** il set storico (remap singolo con press/release
simmetrici, modificatori prima e rilascio inverso, sequenza press-only,
disabled consumato, tasto non mappato riemesso, auto-repeat della combo)
più i nuovi:
- `profile_switch_cycles_and_consumes` — ciclo 1→2→3→1, release/repeat
  consumati;
- `profile_switch_uses_active_profile_key` — conta solo lo switch del
  profilo attivo;
- `profile_switch_releases_tracked_keys` — release_all_tracked dopo una
  combo;
- `taphold_tap` — tocco breve: down+up del tasto di tocco;
- `taphold_hold_via_tick` — tenuta maturata dal tick: combo tracciata,
  rilascio fisico la risale;
- `taphold_permissive_hold` — un altro tasto premuto risolve come tenuta;
- `emergency_combo_toggle` — 2 s con entrambi gli Shift, latch
  anti-ri-trigger, riarmo al rilascio;
- `emergency_combo_disabled_when_shifts_mapped` — shift mappati → niente
  combo d'emergenza.

---

## 14. Limiti noti ed estensioni future

- **Sequenze senza delay**: i passi vengono emessi in fila; nessun timing
  configurabile (scelta deliberata della v0.1; l'architettura `Action` è
  pronta per aggiungerlo).
- **LED fisici non sincronizzati**: il builder uinput di evdev 0.13 non
  supporta le capability `EV_LED`; il LED Caps/Num Lock della tastiera
  fisica può restare spento (sistema operativo comunque coerente, perché
  lo stato logico lo tengono le applicazioni). Risolvibile con ioctl raw o
  con un aggiornamento di evdev.
- **La combo d'emergenza richiede gli Shift liberi**: se un profilo mappa
  uno degli Shift, in quel profilo la combo è disattivata (restano SIGUSR1
  e SIGUSR2).
- **Multi-tastiera**: un solo dispositivo rimappato per processo (per
  supportarne N servirebbe un event loop su più fd — estensione naturale
  del loop con `poll(2)` già in uso).
- **Estensioni previste dall'architettura**: layer temporanei (tasto che
  *tiene* un layer, distinto dai profili), tap-hold con term configurabile
  (oggi `TAPPING_TERM` costante a 200 ms), macro con timing, supporto
  rotella del volume (gli assi REL sono già registrati sulla tastiera
  virtuale).

---

*Documento generato per CtrlDisagio v0.1 — l'ultima sezione della GUIDA.md
resta il riferimento rapido per l'uso quotidiano.*
