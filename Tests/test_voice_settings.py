"""Guards for Settings → Voice: the section, the host route, and where a key may live.

These read the Swift and the Rust as text, for the same reason the other voice guards do: the loop
needs a Mac, a microphone and a paid provider, none of which exist in CI. What they pin is the part
that would be a security story rather than a bug if it drifted — a key that can come back out of the
host, or a settings write that rewrites the host's env file.
"""
from __future__ import annotations

import re
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]

PHONE = (ROOT / "Apps" / "DuneMobile" / "Views" / "SettingsScreen.swift").read_text(encoding="utf-8")
MAC = (ROOT / "Apps" / "DuneMac" / "Views" / "MacSettingsView.swift").read_text(encoding="utf-8")
MODEL = (ROOT / "Sources" / "DuneKit" / "VoiceSettings.swift").read_text(encoding="utf-8")
APP_MODEL = (ROOT / "Sources" / "DuneAppKit" / "AppModel.swift").read_text(encoding="utf-8")
KIT = (ROOT / "Sources" / "DuneKit" / "EndlessSessionPointer.swift").read_text(encoding="utf-8")
ROUTES = (ROOT / "duned" / "src" / "main.rs").read_text(encoding="utf-8")
VOICE = (ROOT / "duned" / "src" / "voice.rs").read_text(encoding="utf-8")
PHONE_CLIENT = (ROOT / "Apps" / "DuneMobile" / "Networking" / "VoiceService.swift").read_text(
    encoding="utf-8")
MAC_CLIENT = (ROOT / "Apps" / "DuneMac" / "Conversation" / "MacVoiceController.swift").read_text(
    encoding="utf-8")
DOCS = (ROOT / "docs" / "APPS.md").read_text(encoding="utf-8")
MAC_SPEECH = (ROOT / "Apps" / "DuneMac" / "Support" / "SpeechReader.swift").read_text(
    encoding="utf-8")
MAC_PANE = (ROOT / "Apps" / "DuneMac" / "Conversation" / "ConversationPane.swift").read_text(
    encoding="utf-8")
PHONE_ROW = (ROOT / "Apps" / "DuneMobile" / "Views" / "MobileTranscript.swift").read_text(
    encoding="utf-8")
PHONE_VOICE = (ROOT / "Apps" / "DuneMobile" / "Views" / "VoiceController.swift").read_text(
    encoding="utf-8")
PHONE_SCREEN = (ROOT / "Apps" / "DuneMobile" / "Views" / "ConversationScreen.swift").read_text(
    encoding="utf-8")


def swift_body(text: str, signature: str) -> str:
    """The body of the first function whose declaration contains *signature*, braces balanced."""
    index = text.index(signature)
    start = text.index("{", index)
    depth = 0
    for position in range(start, len(text)):
        if text[position] == "{":
            depth += 1
        elif text[position] == "}":
            depth -= 1
            if depth == 0:
                return text[start:position + 1]
    raise AssertionError(f"unbalanced braces after {signature!r}")


class TheSectionIsInChat(unittest.TestCase):
    def test_the_phone_draws_voice_inside_the_conversations_group(self) -> None:
        # "inside the chat pane of settings" — the section sits with Chat, before the roster.
        body = swift_body(PHONE, "var body: some View")
        self.assertLess(body.index("chatSection"), body.index("voiceSection"))
        self.assertLess(body.index("voiceSection"), body.index("rosterSection"))
        self.assertIn("groupHeader(\"Conversations\")", body)

    def test_the_mac_has_the_same_section_in_its_chat_tab(self) -> None:
        self.assertIn('Text("Voice")', MAC)
        self.assertIn("voiceKeyRow(provider)", MAC)

    def test_a_provider_row_carries_a_masked_field_and_an_identifier(self) -> None:
        section = swift_body(PHONE, "private func voiceKeyRow")
        self.assertIn("SecureField(", section)
        self.assertIn('"voiceKey-\\(provider.id)"', section)

    def test_the_typed_key_never_survives_a_save(self) -> None:
        body = swift_body(PHONE, "private func saveVoice")
        # Cleared only after the host answered, and only for the provider that was saved.
        self.assertIn("voiceDrafts[provider] = \"\"", body)
        self.assertGreater(body.index("setVoiceSettings"), 0)
        self.assertLess(body.index("setVoiceSettings"), body.index("voiceDrafts[provider] = \"\""))

    def test_an_empty_field_cannot_send_an_empty_key(self) -> None:
        body = swift_body(PHONE, "private func saveVoice")
        self.assertIn("!typed.isEmpty", body)
        self.assertIn("keys[provider] = typed", body)


class TheHostOwnsTheKeys(unittest.TestCase):
    def test_the_route_is_registered_once(self) -> None:
        self.assertEqual(ROUTES.count('"/v1/settings/voice"'), 1)
        self.assertIn("get(voice::get_settings).put(voice::put_settings)", ROUTES)

    def test_the_status_answers_configured_and_never_a_value(self) -> None:
        status = swift_body(VOICE, "fn status(st: &AppState)")
        self.assertIn('"configured"', status)
        # The whole point: the response cannot carry the secret, so it names no key variable.
        for secret in ("groq_key", "eleven_key", "openai_key", "gemini_key"):
            self.assertNotIn(secret, status)
        self.assertNotIn("DUNE_", status)

    def test_the_write_is_the_hosts_own_env_file_at_0600(self) -> None:
        write = swift_body(VOICE, "pub(crate) fn write_env")
        self.assertIn("select_from_process", swift_body(VOICE, "pub async fn put_settings"))
        self.assertIn("from_mode(0o600)", write)
        # Through a temp file and a rename: a crash cannot leave half a key file behind.
        self.assertIn("std::fs::rename(&temp, path)", write)

    def test_only_the_owned_lines_change(self) -> None:
        merge = swift_body(VOICE, "pub(crate) fn merge_env")
        self.assertIn("out.push(line.to_string())", merge)
        self.assertIn("format!(\"{key}={value}\")", merge)

    def test_every_provider_the_pane_offers_is_one_the_host_knows(self) -> None:
        for provider in ("groq", "elevenlabs", "openai", "gemini"):
            self.assertIn(f'id: "{provider}"', VOICE)
        # Capabilities the pickers read, not a hand-kept list in the apps.
        self.assertIn("stt: true", VOICE)
        self.assertIn("tts: true", VOICE)

    def test_gemini_speech_is_wrapped_before_it_reaches_the_player(self) -> None:
        self.assertIn("fn wav_from_pcm16", VOICE)
        self.assertIn('"audio/wav"', VOICE)
        self.assertIn('"audio/mpeg"', VOICE)


class TheAppsAcceptBothContainers(unittest.TestCase):
    def test_the_phone_accepts_the_hosts_two_answers(self) -> None:
        self.assertIn("acceptedSynthesisMimeTypes", PHONE_CLIENT)
        self.assertIn("audio/wav", PHONE_CLIENT)

    def test_the_mac_accepts_the_hosts_two_answers(self) -> None:
        self.assertIn("acceptedSynthesisMimeTypes", MAC_CLIENT)
        self.assertIn("audio/wav", MAC_CLIENT)


class TheBodyCarriesOnlyWhatTheOwnerTyped(unittest.TestCase):
    def test_keys_are_omitted_when_empty_and_clear_when_asked(self) -> None:
        body = swift_body(MODEL, "public static func body(")
        self.assertIn("if !keys.isEmpty", body)
        self.assertIn("if !clear.isEmpty", body)

    def test_both_apps_reach_the_host_through_the_same_model_method(self) -> None:
        self.assertIn("public func setVoiceSettings(keys:", APP_MODEL)
        self.assertIn("func setVoiceSettings(_ body: [String: Any]) async throws", KIT)
        self.assertIn("model.setVoiceSettings(", PHONE)
        self.assertIn("store.model.setVoiceSettings(", MAC)


class TheDocsSayWhereTheKeysLive(unittest.TestCase):
    def test_the_voice_section_is_documented(self) -> None:
        self.assertIn("Settings → Chat → **Voice**", DOCS)
        self.assertIn("gpt-live", DOCS)

    def test_the_realtime_limit_is_not_promised(self) -> None:
        # The pane stores an OpenAI key for one-shot speech, not for the realtime API; saying so is
        # what keeps the settings honest.
        self.assertRegex(DOCS, r"realtime")


class TheVoicePickers(unittest.TestCase):
    def test_the_host_lists_the_speaking_providers_voices(self) -> None:
        self.assertEqual(ROUTES.count('"/v1/settings/voice/voices"'), 1)
        self.assertIn("get(voice::voices)", ROUTES)
        self.assertIn("elevenlabs_voices(&cfg)", VOICE)
        # The two fixed catalogues are answered without a network round trip.
        self.assertIn("OPENAI_VOICES", VOICE)
        self.assertIn("GEMINI_VOICES", VOICE)

    def test_a_choice_is_stored_per_provider(self) -> None:
        self.assertIn('"tts_voice": cfg.selected_voice()', VOICE)
        self.assertIn("voice_env_var(p.id)", VOICE)
        for variable in ("DUNE_VOICE_ID", "DUNE_VOICE_OPENAI_VOICE", "DUNE_VOICE_GEMINI_VOICE"):
            self.assertIn(variable, VOICE)

    def test_both_panes_draw_the_picker_for_the_active_provider(self) -> None:
        self.assertIn("public struct VoiceOption", MODEL)
        self.assertIn("ttsVoice", MODEL)
        self.assertIn('"voiceTtsVoicePicker"', PHONE)
        self.assertIn('Picker("Voice"', MAC)
        self.assertIn("func voiceOptions()", KIT)


class ReadAloudUsesTheHostsVoice(unittest.TestCase):
    def test_the_mac_tries_the_host_before_the_system_voice(self) -> None:
        self.assertIn("remoteSynthesize", MAC_SPEECH)
        self.assertIn("AVAudioPlayer", MAC_SPEECH)
        self.assertIn("synthesizeVoice", MAC_PANE)

    def test_the_phone_tries_the_host_and_falls_back(self) -> None:
        self.assertIn("builtInSpeller", PHONE_VOICE)
        self.assertIn("onReadAloud", PHONE_ROW)
        self.assertIn("voice.speak(text)", PHONE_SCREEN)


if __name__ == "__main__":
    unittest.main()
