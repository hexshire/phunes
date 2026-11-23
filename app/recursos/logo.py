"""El logo de Phunes, "el teléfono que ve": un teléfono de escritorio viejo cuyo disco es un ojo abierto.
Escribe logo.svg (la silueta, 64 × 64, un solo path con currentColor: la app la pinta con el color de acento)
e icono.svg (el ícono de la app, lienzo de 1024 con la grilla de macOS). Después, iconos.py arma los PNG.
Correr: python3 -I app/recursos/logo.py && python3 -I app/recursos/iconos.py"""
import os

AQUI = os.path.dirname(os.path.abspath(__file__))
F = lambda v: f"{v:.2f}".rstrip("0").rstrip(".")


def P(x, y):
    return f"{F(x)} {F(y)}"


def rrect(x, y, w, h, r):
    """Rectángulo redondeado, en el sentido de las agujas del reloj."""
    r = min(r, w / 2, h / 2)
    return (f"M{P(x + r, y)}H{F(x + w - r)}A{F(r)} {F(r)} 0 0 1 {P(x + w, y + r)}"
            f"V{F(y + h - r)}A{F(r)} {F(r)} 0 0 1 {P(x + w - r, y + h)}"
            f"H{F(x + r)}A{F(r)} {F(r)} 0 0 1 {P(x, y + h - r)}"
            f"V{F(y + r)}A{F(r)} {F(r)} 0 0 1 {P(x + r, y)}Z")


def circulo(cx, cy, r):
    return f"M{P(cx - r, cy)}A{F(r)} {F(r)} 0 0 1 {P(cx + r, cy)}A{F(r)} {F(r)} 0 0 1 {P(cx - r, cy)}Z"


def almendra_hueca(c, s, cx, cy):
    """Almendra (dos arcos, puntas en cx±c, alto cy±s) al revés de las agujas del reloj: un agujero."""
    r = F((c * c + s * s) / (2 * s))
    return f"M{P(cx + c, cy)}A{r} {r} 0 0 0 {P(cx - c, cy)}A{r} {r} 0 0 0 {P(cx + c, cy)}Z"


def silueta():
    # El tubo (arco y dos copas) sobre una base trapecio cuyo disco es un ojo abierto (almendra hueca y pupila).
    tubo = "M8 20Q32 -4 56 20L45.5 22Q32 8 18.5 22Z" + rrect(3, 16, 20, 12, 5) + rrect(41, 16, 20, 12, 5)
    base = "M18 32H46Q49 32 50 35L57 56Q58 60 54 60H10Q6 60 7 56L14 35Q15 32 18 32Z"
    return tubo + base + almendra_hueca(15, 8, 32, 46.5) + circulo(32, 46.5, 4)


# El ícono: fondo y dibujo en degradé (arriba, abajo), escala y corrimiento del dibujo de 64 en el lienzo.
FONDO, DIBUJO, ESCALA, DY = ("#5e9bfa", "#2257cc"), ("#ffffff", "#e3ecfd"), 8.2, -4


def logo_svg(d):
    return ('<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 64 64">'
            f'<title>Phunes – The telephone that sees</title><path fill="currentColor" d="{d}"/></svg>\n')


def icono_svg(d):
    corrido = 512 - 32 * ESCALA
    return (
        '<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 1024 1024">'
        '<title>Phunes – The telephone that sees (app icon)</title>'
        '<defs>'
        f'<linearGradient id="bg" x1="0" y1="0" x2="0" y2="1"><stop offset="0" stop-color="{FONDO[0]}"/>'
        f'<stop offset="1" stop-color="{FONDO[1]}"/></linearGradient>'
        f'<linearGradient id="fg" x1="0" y1="0" x2="0" y2="1"><stop offset="0" stop-color="{DIBUJO[0]}"/>'
        f'<stop offset="1" stop-color="{DIBUJO[1]}"/></linearGradient>'
        '<filter id="sh" x="-10%" y="-10%" width="120%" height="130%">'
        '<feDropShadow dx="0" dy="10" stdDeviation="14" flood-color="#000" flood-opacity=".3"/></filter>'
        '</defs>'
        '<rect x="100" y="100" width="824" height="824" rx="185" fill="url(#bg)" filter="url(#sh)"/>'
        '<rect x="101.5" y="101.5" width="821" height="821" rx="183.5" fill="none" stroke="#fff" '
        'stroke-opacity=".12" stroke-width="3"/>'
        f'<path transform="translate({F(corrido)} {F(corrido + DY)}) scale({F(ESCALA)})" fill="url(#fg)" d="{d}"/>'
        '</svg>\n')


if __name__ == "__main__":
    d = silueta()
    open(os.path.join(AQUI, "logo.svg"), "w").write(logo_svg(d))
    open(os.path.join(AQUI, "icono.svg"), "w").write(icono_svg(d))
    print("logo.svg e icono.svg")
