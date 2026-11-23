"""Arma los PNG del logo a partir de logo.svg e icono.svg (los escribe logo.py), con Google Chrome sin ventana
y `sips` (macOS): logo-mascara.png (la silueta blanca sobre transparente, 256 px: la app la tiñe con el color de
acento) e icono/icon_<lado>x<lado>[@2x].png (de 16 a 1024 px: el .icns de app/instalar.sh, el ícono de la
ventana y el de Linux). Los PNG van en el repo: instalar la app no pide Chrome.
Correr: python3 -I app/recursos/logo.py && python3 -I app/recursos/iconos.py"""
import os
import shutil
import subprocess
import tempfile

AQUI = os.path.dirname(os.path.abspath(__file__))
CHROME = "/Applications/Google Chrome.app/Contents/MacOS/Google Chrome"
LADOS = (16, 32, 128, 256, 512)


def foto(svg, lado, color, salida, temporal):
    """Saca una foto de `svg` a `lado` px, sobre transparente."""
    svg = svg.replace("<svg ", f'<svg width="{lado}" height="{lado}" style="display:block;color:{color}" ', 1)
    pagina = os.path.join(temporal, "pagina.html")
    open(pagina, "w").write(f"<!doctype html><html><body style='margin:0;background:transparent'>{svg}</body></html>")
    subprocess.run([CHROME, "--headless=new", "--disable-gpu", "--hide-scrollbars", "--force-device-scale-factor=1",
                    f"--user-data-dir={os.path.join(temporal, 'perfil')}", "--default-background-color=00000000",
                    f"--window-size={lado},{lado}", f"--screenshot={salida}", "file://" + pagina],
                   stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL, timeout=120, check=True)


def main():
    temporal = tempfile.mkdtemp(prefix="phunes-iconos-")
    try:
        foto(open(os.path.join(AQUI, "logo.svg")).read(), 256, "#ffffff", os.path.join(AQUI, "logo-mascara.png"), temporal)
        carpeta = os.path.join(AQUI, "icono")
        os.makedirs(carpeta, exist_ok=True)
        grande = os.path.join(carpeta, "icon_512x512@2x.png")
        foto(open(os.path.join(AQUI, "icono.svg")).read(), 1024, "#000000", grande, temporal)
        for lado in LADOS:
            for nombre, px in ((f"icon_{lado}x{lado}.png", lado), (f"icon_{lado}x{lado}@2x.png", 2 * lado)):
                if px != 1024:
                    subprocess.run(["sips", "-z", str(px), str(px), grande, "--out", os.path.join(carpeta, nombre)],
                                   stdout=subprocess.DEVNULL, check=True)
    finally:
        shutil.rmtree(temporal, ignore_errors=True)
    print("logo-mascara.png e icono/")


if __name__ == "__main__":
    main()
