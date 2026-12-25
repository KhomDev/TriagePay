import importlib.util
import os
import pathlib

LEAKAGE_MODULE_ENV = "APS_LEAKAGE_MODULE"


class PublicGuardError(RuntimeError):
    pass


def _default_module_path() -> pathlib.Path:
    return (
        pathlib.Path(__file__).resolve().parents[2]
        / "knowledge-compiler"
        / "knowledge_compiler"
        / "leakage.py"
    )


_MODULE = None


def _leakage():
    global _MODULE
    if _MODULE is None:
        path = pathlib.Path(os.environ.get(LEAKAGE_MODULE_ENV) or _default_module_path())
        if not path.is_file():
            raise PublicGuardError("the public-report leakage guard is unavailable")
        spec = importlib.util.spec_from_file_location("aps_public_guard_leakage", path)
        module = importlib.util.module_from_spec(spec)
        spec.loader.exec_module(module)
        _MODULE = module
    return _MODULE


def leakage_classes(text: str, digests=None) -> list:
    module = _leakage()
    try:
        return module.scan_public_text(text or "", digests)
    except module.DenylistError as err:
        raise PublicGuardError("the private denylist could not be loaded") from err


def is_clean(text: str, digests=None) -> bool:
    return not leakage_classes(text, digests)
