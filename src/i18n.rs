//! Small localization table for the native UI, tray menu, and status messages.
//! English is the fallback. Spanish and German are included; unknown keys or
//! languages fall back to English so a partial translation can never blank the
//! interface.

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Lang {
    En,
    Es,
    De,
}

impl Lang {
    pub fn parse(value: &str) -> Self {
        match value.trim().to_ascii_lowercase().as_str() {
            "es" | "es-es" | "spanish" | "español" | "espanol" => Lang::Es,
            "de" | "de-de" | "german" | "deutsch" => Lang::De,
            _ => Lang::En,
        }
    }

    pub fn id(self) -> &'static str {
        match self {
            Lang::En => "en",
            Lang::Es => "es",
            Lang::De => "de",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Lang::En => "English",
            Lang::Es => "Español",
            Lang::De => "Deutsch",
        }
    }
}

/// All localizable keys, used by tests to guarantee complete translations.
pub const KEYS: &[&str] = &[
    "nav.home",
    "nav.features",
    "nav.updates",
    "nav.recommendations",
    "nav.calibration",
    "nav.settings",
    "common.start",
    "common.stop",
    "common.refresh",
    "common.save",
    "common.cancel",
    "common.on",
    "common.off",
    "common.running",
    "common.stopped",
    "home.title",
    "home.subtitle",
    "home.neural",
    "calibration.title",
    "calibration.subtitle",
    "calibration.voice_prob",
    "calibration.rms",
    "calibration.pitch",
    "calibration.me",
    "calibration.not_me",
    "calibration.need_processor",
    "calibration.tip",
    "settings.title",
    "settings.subtitle",
    "settings.theme",
    "settings.accent",
    "settings.windows_accent",
    "settings.windows_accent_hint",
    "settings.language",
    "settings.window_tray",
    "settings.about",
    "settings.shortcuts",
    "settings.shortcuts_hint",
    "profiles.title",
    "profiles.active",
    "profiles.save",
    "profiles.saved",
    "tray.open",
    "tray.processor_running",
    "tray.processor_stopped",
    "tray.start",
    "tray.stop",
    "tray.bypass",
    "tray.auto_level",
    "tray.presence",
    "tray.gain_up",
    "tray.gain_down",
    "tray.label_me",
    "tray.label_not_me",
    "tray.check_updates",
    "tray.profiles",
    "tray.quit",
    "autoscroll.hint",
    "status.running",
    "status.stopped",
];

pub fn translate(lang: Lang, key: &str) -> &'static str {
    match (lang, key) {
        (_, "nav.home") => match lang { Lang::Es => "Inicio", Lang::De => "Start", _ => "Home" },
        (_, "nav.features") => match lang { Lang::Es => "Funciones", Lang::De => "Funktionen", _ => "Features" },
        (_, "nav.updates") => match lang { Lang::Es => "Actualizaciones", Lang::De => "Updates", _ => "Updates" },
        (_, "nav.recommendations") => match lang { Lang::Es => "Recomendaciones", Lang::De => "Empfehlungen", _ => "Recommendations" },
        (_, "nav.calibration") => match lang { Lang::Es => "Calibración", Lang::De => "Kalibrierung", _ => "Calibration" },
        (_, "nav.settings") => match lang { Lang::Es => "Ajustes", Lang::De => "Einstellungen", _ => "Settings" },
        (_, "common.start") => match lang { Lang::Es => "Iniciar", Lang::De => "Starten", _ => "Start" },
        (_, "common.stop") => match lang { Lang::Es => "Detener", Lang::De => "Stoppen", _ => "Stop" },
        (_, "common.refresh") => match lang { Lang::Es => "Actualizar", Lang::De => "Aktualisieren", _ => "Refresh" },
        (_, "common.save") => match lang { Lang::Es => "Guardar", Lang::De => "Speichern", _ => "Save" },
        (_, "common.cancel") => match lang { Lang::Es => "Cancelar", Lang::De => "Abbrechen", _ => "Cancel" },
        (_, "common.on") => match lang { Lang::Es => "Activado", Lang::De => "Ein", _ => "On" },
        (_, "common.off") => match lang { Lang::Es => "Desactivado", Lang::De => "Aus", _ => "Off" },
        (_, "common.running") => match lang { Lang::Es => "En ejecución", Lang::De => "Läuft", _ => "Running" },
        (_, "common.stopped") => match lang { Lang::Es => "Detenido", Lang::De => "Gestoppt", _ => "Stopped" },
        (_, "home.title") => match lang { Lang::Es => "Procesamiento de voz", Lang::De => "Sprachverarbeitung", _ => "Voice processing" },
        (_, "home.subtitle") => match lang { Lang::Es => "Controla la limpieza del micrófono y mira el estado en vivo.", Lang::De => "Mikrofon-Bereinigung steuern und Live-Status sehen.", _ => "Control your microphone cleanup and see live status." },
        (_, "home.neural") => match lang { Lang::Es => "Aislamiento neuronal", Lang::De => "Neuronale Isolation", _ => "Neural isolation" },
        (_, "calibration.title") => match lang { Lang::Es => "Asistente de calibración", Lang::De => "Kalibrierungsassistent", _ => "Calibration wizard" },
        (_, "calibration.subtitle") => match lang { Lang::Es => "Marca tu voz y enséñale qué no eres tú.", Lang::De => "Eigene Stimme markieren und beibringen, was nicht du ist.", _ => "Label your voice and teach it what is not you." },
        (_, "calibration.voice_prob") => match lang { Lang::Es => "Probabilidad de voz", Lang::De => "Sprachwahrscheinlichkeit", _ => "Voice probability" },
        (_, "calibration.rms") => match lang { Lang::Es => "Nivel de entrada", Lang::De => "Eingangspegel", _ => "Input level" },
        (_, "calibration.pitch") => match lang { Lang::Es => "Tono detectado", Lang::De => "Erkannte Tonhöhe", _ => "Detected pitch" },
        (_, "calibration.me") => match lang { Lang::Es => "Marcar como YO", Lang::De => "Als ICH markieren", _ => "Label as ME" },
        (_, "calibration.not_me") => match lang { Lang::Es => "Marcar como NO YO", Lang::De => "Als NICHT ICH markieren", _ => "Label as NOT ME" },
        (_, "calibration.need_processor") => match lang { Lang::Es => "Inicia el procesador para ver la voz en vivo y etiquetar.", Lang::De => "Starte den Prozessor, um Live-Stimme zu sehen und zu markieren.", _ => "Start the processor to see live voice data and label it." },
        (_, "calibration.tip") => match lang { Lang::Es => "Habla con tu tono normal y pulsa YO. Reproduce la TV u otra voz y pulsa NO YO.", Lang::De => "Sprich normal und wähle ICH. Spiele TV oder eine andere Stimme ab und wähle NICHT ICH.", _ => "Speak normally and click ME. Play the TV or another voice and click NOT ME." },
        (_, "settings.title") => match lang { Lang::Es => "Ajustes", Lang::De => "Einstellungen", _ => "Settings" },
        (_, "settings.subtitle") => match lang { Lang::Es => "Apariencia, inicio y comportamiento en segundo plano.", Lang::De => "Darstellung, Start und Hintergrundverhalten.", _ => "Appearance, startup, and background behavior." },
        (_, "settings.theme") => match lang { Lang::Es => "Tema", Lang::De => "Design", _ => "Theme" },
        (_, "settings.accent") => match lang { Lang::Es => "Color de acento", Lang::De => "Akzentfarbe", _ => "Accent color" },
        (_, "settings.windows_accent") => match lang { Lang::Es => "Acento de Windows", Lang::De => "Windows-Akzent", _ => "Windows accent" },
        (_, "settings.windows_accent_hint") => match lang { Lang::Es => "Usa el color de acento nativo de Windows y sigue sus cambios.", Lang::De => "Verwendet die native Windows-Akzentfarbe und folgt Änderungen.", _ => "Use the native Windows accent color and follow changes to it." },
        (_, "settings.language") => match lang { Lang::Es => "Idioma", Lang::De => "Sprache", _ => "Language" },
        (_, "settings.window_tray") => match lang { Lang::Es => "Ventana y bandeja", Lang::De => "Fenster und Taskleiste", _ => "Window and tray" },
        (_, "settings.about") => match lang { Lang::Es => "Acerca de", Lang::De => "Über", _ => "About" },
        (_, "settings.shortcuts") => match lang { Lang::Es => "Atajos de teclado", Lang::De => "Tastenkürzel", _ => "Keyboard shortcuts" },
        (_, "settings.shortcuts_hint") => match lang { Lang::Es => "Ctrl+1..6 cambia de pestaña. F5 actualiza. Esc cancela el selector o el autodesplazamiento. Clic central inicia el autodesplazamiento.", Lang::De => "Strg+1..6 wechselt Tabs. F5 aktualisiert. Esc bricht Pipette oder Autoscroll ab. Mittlere Maustaste startet Autoscroll.", _ => "Ctrl+1..6 switches tabs. F5 refreshes. Esc cancels the picker or autoscroll. Middle-click starts autoscroll." },
        (_, "profiles.title") => match lang { Lang::Es => "Perfiles de voz", Lang::De => "Stimmprofile", _ => "Voice profiles" },
        (_, "profiles.active") => match lang { Lang::Es => "Activo", Lang::De => "Aktiv", _ => "Active" },
        (_, "profiles.save") => match lang { Lang::Es => "Guardar como…", Lang::De => "Speichern als…", _ => "Save as..." },
        (_, "profiles.saved") => match lang { Lang::Es => "Perfiles guardados", Lang::De => "Gespeicherte Profile", _ => "Saved profiles" },
        (_, "tray.open") => match lang { Lang::Es => "Abrir Microphone Utilities…", Lang::De => "Microphone Utilities öffnen…", _ => "Open Microphone Utilities..." },
        (_, "tray.processor_running") => match lang { Lang::Es => "Procesador: en ejecución", Lang::De => "Prozessor: läuft", _ => "Processor: running" },
        (_, "tray.processor_stopped") => match lang { Lang::Es => "Procesador: detenido", Lang::De => "Prozessor: gestoppt", _ => "Processor: stopped" },
        (_, "tray.start") => match lang { Lang::Es => "Iniciar procesador", Lang::De => "Prozessor starten", _ => "Start processor" },
        (_, "tray.stop") => match lang { Lang::Es => "Detener procesador", Lang::De => "Prozessor stoppen", _ => "Stop processor" },
        (_, "tray.bypass") => match lang { Lang::Es => "Omitir procesamiento", Lang::De => "Umgehen", _ => "Bypass" },
        (_, "tray.auto_level") => match lang { Lang::Es => "Nivel automático (AGC)", Lang::De => "Auto-Pegel (AGC)", _ => "Auto-level (AGC)" },
        (_, "tray.presence") => match lang { Lang::Es => "Presencia estéreo", Lang::De => "Stereo-Präsenz", _ => "Stereo presence" },
        (_, "tray.gain_up") => match lang { Lang::Es => "Ganancia de voz +3 dB", Lang::De => "Sprachverstärkung +3 dB", _ => "Voice gain +3 dB" },
        (_, "tray.gain_down") => match lang { Lang::Es => "Ganancia de voz -3 dB", Lang::De => "Sprachverstärkung -3 dB", _ => "Voice gain -3 dB" },
        (_, "tray.label_me") => match lang { Lang::Es => "Etiquetar último audio: YO", Lang::De => "Letztes Audio markieren: ICH", _ => "Label last audio: ME" },
        (_, "tray.label_not_me") => match lang { Lang::Es => "Etiquetar último audio: NO YO", Lang::De => "Letztes Audio markieren: NICHT ICH", _ => "Label last audio: NOT ME" },
        (_, "tray.check_updates") => match lang { Lang::Es => "Buscar actualizaciones", Lang::De => "Nach Updates suchen", _ => "Check for updates" },
        (_, "tray.profiles") => match lang { Lang::Es => "Perfiles", Lang::De => "Profile", _ => "Profiles" },
        (_, "tray.quit") => match lang { Lang::Es => "Salir de Microphone Utilities", Lang::De => "Microphone Utilities beenden", _ => "Quit Microphone Utilities" },
        (_, "autoscroll.hint") => match lang { Lang::Es => "Desplazamiento automático activo · clic para detener", Lang::De => "Autoscroll aktiv · Klick zum Beenden", _ => "Autoscroll active · click to stop" },
        (_, "status.running") => match lang { Lang::Es => "Procesador en ejecución", Lang::De => "Prozessor läuft", _ => "Processor running" },
        (_, "status.stopped") => match lang { Lang::Es => "Procesador detenido", Lang::De => "Prozessor gestoppt", _ => "Processor stopped" },
        _ => "???",
    }
}

/// Translate for a language id string (unknown values fall back to English).
pub fn t(lang_id: &str, key: &str) -> &'static str {
    translate(Lang::parse(lang_id), key)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_key_is_translated_in_every_language() {
        for key in KEYS {
            for lang in [Lang::En, Lang::Es, Lang::De] {
                let text = translate(lang, key);
                assert_ne!(text, "???", "missing {:?} for {:?}", key, lang);
                assert!(!text.trim().is_empty(), "empty {:?} for {:?}", key, lang);
            }
        }
        assert_eq!(translate(Lang::Es, "nav.calibration"), "Calibración");
        assert_eq!(t("de", "tray.quit"), "Microphone Utilities beenden");
        assert_eq!(t("unknown", "nav.home"), "Home");
    }
}
