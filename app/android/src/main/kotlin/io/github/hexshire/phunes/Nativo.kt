package io.github.hexshire.phunes

/**
 * Lo que Kotlin le avisa a la app de Rust (app/src/android.rs, en libphunes_app.so). Va aparte de la
 * Activity para que otro componente de la app en el mismo proceso (un servicio NFC, `HostApduService`)
 * pueda sumar lo suyo acá; ese tendría que cargar la biblioteca él mismo (`System.loadLibrary("phunes_app")`)
 * si la Activity no está abierta.
 */
object Nativo {
    /** Lo que tapan las barras del sistema y el teclado, en píxeles. */
    @JvmStatic external fun bordes(izquierda: Int, arriba: Int, derecha: Int, abajo: Int)

    /** El texto del teclado cambió (Rust lo lee de GameActivity en el próximo cuadro). */
    @JvmStatic external fun cambioElTexto()

    /** El modo oscuro del teléfono (al abrir y cada vez que cambia). */
    @JvmStatic external fun noche(oscuro: Boolean)

    /** Enter ("listo", "enviar") en el teclado. */
    @JvmStatic external fun enter()

    @JvmStatic external fun tecladoVisible(visible: Boolean)

    @JvmStatic external fun atras()

    @JvmStatic external fun alPermiso(concedido: Boolean)
}
