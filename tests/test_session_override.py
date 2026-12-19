from nvbroadcast.core import config as cfgmod


def _isolate(monkeypatch, tmp_path):
    monkeypatch.setattr(cfgmod, "CONFIG_DIR", tmp_path)
    monkeypatch.setattr(cfgmod, "CONFIG_FILE", tmp_path / "config.toml")
    for name in ("CONFIG_BACKUP_FILE", "CONFIG_BACKUP"):
        if hasattr(cfgmod, name):
            monkeypatch.setattr(cfgmod, name, tmp_path / "config.toml.bak")
    monkeypatch.setattr(cfgmod, "_session_snapshot", None)


def test_automatic_downgrade_is_not_persisted(monkeypatch, tmp_path):
    _isolate(monkeypatch, tmp_path)
    config = cfgmod.AppConfig()
    config.mode_key = "vulkan_quality"
    config.video.quality_preset = "quality"
    config.video.width, config.video.height = 1920, 1080
    cfgmod.save_config(config)

    cfgmod.begin_session_override(config)           # Auto-tune is about to downgrade
    config.mode_key = "cpu_low"
    config.video.quality_preset = "performance"
    config.video.width, config.video.height = 640, 360
    config.video.model = "isnet"                    # an unrelated, real user change
    cfgmod.save_config(config)

    assert config.mode_key == "cpu_low"             # in-memory session state intact
    saved = cfgmod._config_from_toml(
        __import__("tomllib").loads((tmp_path / "config.toml").read_text()))
    assert saved.mode_key == "vulkan_quality"
    assert saved.video.quality_preset == "quality"
    assert (saved.video.width, saved.video.height) == (1920, 1080)
    assert saved.video.model == "isnet"             # other settings still persist


def test_explicit_choice_ends_the_override(monkeypatch, tmp_path):
    _isolate(monkeypatch, tmp_path)
    config = cfgmod.AppConfig()
    cfgmod.begin_session_override(config)
    config.mode_key = "cpu_low"
    cfgmod.end_session_override()
    cfgmod.save_config(config)
    saved = cfgmod._config_from_toml(
        __import__("tomllib").loads((tmp_path / "config.toml").read_text()))
    assert saved.mode_key == "cpu_low"
