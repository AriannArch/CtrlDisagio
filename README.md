# CtrlDisagio

Remapper generico per tastiere su Linux, scritto in Rust (`evdev` + `uinput`).
Scegli la tastiera dalla GUI, clicchi il tasto sul layout, gli assegni una
combinazione premendola fisicamente, salvi. Solo la tastiera scelta viene
intercettata: le altre restano intatte.

Funzionalità:

- Rimappatura: tasto singolo, combinazione, sequenza, disabilitato, passthrough
- GUI (egui) con layout ISO-ITA cliccabile e cattura fisica della combo
- Config TOML con ricaricamento a caldo (file mtime, SIGHUP o IPC)
- Grab esclusivo della sola tastiera scelta + tastiera virtuale uinput
- Ricaricamento conservativo: config non valida → resta la precedente
- Riconnessione automatica, modalità emergenza (SIGUSR1/SIGUSR2)
- Unit test del motore di mapping

## Compilazione

```bash
cargo build --release
# binari: target/release/ctrldisagio e target/release/ctrldisagio-gui
```

## Uso

```bash
sudo ./target/release/ctrldisagio &    # demone
./target/release/ctrldisagio-gui       # GUI di configurazione
```

Guida completa: [GUIDA.md](GUIDA.md).
