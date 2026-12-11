from __future__ import annotations

import threading
import time
from typing import Any

import sounddevice as sd

from bindcurse.core.config import CHANNELS, SAMPLE_RATE


class WindowsAudioBackend:
    """Manages virtual mic via VB-Cable and monitoring via PortAudio/sounddevice."""

    _MONITOR_RETRY_COOLDOWN_SEC: float = 2.5

    def __init__(
        self, sample_rate: int = SAMPLE_RATE, channels: int = CHANNELS
    ) -> None:
        self.sample_rate = sample_rate
        self.channels = channels
        self.sd_mic_stream: Any = None
        self.sd_monitor_stream: Any = None
        self._mic_lock = threading.Lock()
        self._monitor_lock = threading.Lock()
        self._monitor_retry_after: float = 0.0

    def setup(self) -> tuple[bool, str, str]:
        """
        Finds VB-Cable input device and opens a RawOutputStream.
        Returns (success, device_label, status_message).
        """
        try:
            devices = sd.query_devices()
            cable_index: int | None = None
            cable_name: str = ""
            last_exc: Exception | None = None

            for idx, dev in enumerate(devices):
                name = str(dev.get("name", ""))
                max_out = int(dev.get("max_output_channels", 0))
                if max_out > 0 and (
                    "cable input" in name.lower() or "vb-audio" in name.lower()
                ):
                    try:
                        stream = sd.RawOutputStream(
                            samplerate=self.sample_rate,
                            channels=self.channels,
                            dtype="int16",
                            device=idx,
                            latency="low",
                        )
                        stream.start()
                        with self._mic_lock:
                            self.sd_mic_stream = stream
                        cable_index = idx
                        cable_name = name
                        return True, cable_name, f"Conectado a VB-Cable: {cable_name}"
                    except Exception as exc:
                        last_exc = exc
                        continue

            if cable_index is None:
                if last_exc is not None:
                    return False, "Error", f"Error abriendo VB-Cable: {last_exc}"
                msg = (
                    "No se detectó 'CABLE Input (VB-Audio Virtual Cable)'. "
                    "Instala VB-Cable en Windows y reinicia el micrófono virtual."
                )
                return False, "No encontrado", msg

            return True, cable_name, f"Conectado a VB-Cable: {cable_name}"
        except Exception as exc:
            return False, "Error", f"Error abriendo VB-Cable: {exc}"

    def write_mic(self, mic_bytes: bytes) -> None:
        with self._mic_lock:
            stream = self.sd_mic_stream
            if stream is not None:
                try:
                    stream.write(mic_bytes)
                except Exception:
                    pass

    def _ensure_monitor_locked(self) -> None:
        if self.sd_monitor_stream is not None:
            return
        now = time.monotonic()
        if now < self._monitor_retry_after:
            return
        try:
            stream = sd.RawOutputStream(
                samplerate=self.sample_rate,
                channels=self.channels,
                dtype="int16",
                latency="low",
            )
            stream.start()
            self.sd_monitor_stream = stream
            self._monitor_retry_after = 0.0
        except Exception:
            self.sd_monitor_stream = None
            self._monitor_retry_after = now + self._MONITOR_RETRY_COOLDOWN_SEC

    def ensure_monitor(self) -> None:
        with self._monitor_lock:
            self._ensure_monitor_locked()

    def stop_monitor(self) -> None:
        with self._monitor_lock:
            self._monitor_retry_after = 0.0
            if self.sd_monitor_stream is not None:
                try:
                    self.sd_monitor_stream.stop()
                    self.sd_monitor_stream.close()
                except Exception:
                    pass
                self.sd_monitor_stream = None

    def write_monitor(self, monitor_bytes: bytes) -> None:
        with self._monitor_lock:
            self._ensure_monitor_locked()
            stream = self.sd_monitor_stream
            if stream is not None:
                try:
                    stream.write(monitor_bytes)
                except Exception:
                    pass

    def cleanup(self) -> None:
        with self._mic_lock:
            if self.sd_mic_stream is not None:
                try:
                    self.sd_mic_stream.stop()
                    self.sd_mic_stream.close()
                except Exception:
                    pass
                self.sd_mic_stream = None

        self.stop_monitor()
