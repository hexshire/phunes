package io.github.hexshire.phunes

import android.Manifest
import android.content.ClipData
import android.content.ClipboardManager
import android.content.pm.PackageManager
import android.content.res.Configuration
import android.os.Bundle
import android.os.PersistableBundle
import android.os.VibrationEffect
import android.os.Vibrator
import android.text.InputType
import android.view.View
import android.view.inputmethod.EditorInfo
import android.view.inputmethod.InputMethodManager
import androidx.activity.OnBackPressedCallback
import androidx.core.view.WindowCompat
import androidx.core.view.WindowInsetsCompat
import com.google.androidgamesdk.GameActivity
import com.google.androidgamesdk.gametextinput.State

/**
 * La pantalla de Phunes: GameActivity con la app de Rust (libphunes_app.so, que GameActivity carga en
 * onCreate y corre en su propio hilo). Acá va solo lo que egui no hace en Android: avisarle a Rust los
 * bordes (barras del sistema y teclado), los cambios del texto del teclado, Enter y atrás (por `Nativo`),
 * y lo que Rust pide por JNI desde su hilo: el portapapeles, el tipo de teclado, el permiso del micrófono,
 * los íconos de las barras del sistema, vibrar y mandar la app al fondo.
 */
class Principal : GameActivity() {
    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        avisarNoche(resources.configuration)
        // Atrás lo decide Rust: cerrar lo de encima, volver a la lista o mandar la app al fondo.
        onBackPressedDispatcher.addCallback(this, object : OnBackPressedCallback(true) {
            override fun handleOnBackPressed() = Nativo.atras()
        })
    }

    override fun onApplyWindowInsets(v: View, insets: WindowInsetsCompat): WindowInsetsCompat {
        val tapado = insets.getInsets(
            WindowInsetsCompat.Type.systemBars() or WindowInsetsCompat.Type.displayCutout() or WindowInsetsCompat.Type.ime(),
        )
        Nativo.bordes(tapado.left, tapado.top, tapado.right, tapado.bottom)
        return super.onApplyWindowInsets(v, insets)
    }

    override fun stateChanged(newState: State, dismissed: Boolean) {
        super.stateChanged(newState, dismissed)
        Nativo.cambioElTexto()
    }

    override fun onEditorAction(action: Int) {
        super.onEditorAction(action)
        Nativo.enter()
    }

    // El modo oscuro cambia sin recrear la Activity (ver el manifest): se le avisa a Rust.
    override fun onConfigurationChanged(newConfig: Configuration) {
        super.onConfigurationChanged(newConfig)
        avisarNoche(newConfig)
    }

    private fun avisarNoche(c: Configuration) =
        Nativo.noche((c.uiMode and Configuration.UI_MODE_NIGHT_MASK) == Configuration.UI_MODE_NIGHT_YES)

    override fun onSoftwareKeyboardVisibilityChanged(visible: Boolean) {
        super.onSoftwareKeyboardVisibilityChanged(visible)
        Nativo.tecladoVisible(visible)
    }

    // ───────────── lo que llama Rust (por JNI, desde su hilo) ─────────────

    /** Al portapapeles del sistema, marcado como sensible (una invitación o un respaldo llevan secretos). */
    fun copiar(texto: String) = runOnUiThread {
        val clip = ClipData.newPlainText("Phunes", texto)
        clip.description.extras = PersistableBundle().apply { putBoolean(EXTRA_SENSIBLE, true) }
        getSystemService(ClipboardManager::class.java).setPrimaryClip(clip)
    }

    /**
     * El teclado para el campo con el foco: 0 texto, 1 la caja de la sala (Enter manda), 2 contraseña (sin
     * sugerencias ni portapapeles), 3 un secreto que se pega, como una invitación (sin sugerencias, con el
     * portapapeles del teclado).
     */
    fun tipoDeTeclado(tipo: Int) = runOnUiThread {
        val clase = when (tipo) {
            2 -> InputType.TYPE_CLASS_TEXT or InputType.TYPE_TEXT_VARIATION_PASSWORD
            3 -> InputType.TYPE_CLASS_TEXT or InputType.TYPE_TEXT_FLAG_NO_SUGGESTIONS
            else -> InputType.TYPE_CLASS_TEXT or InputType.TYPE_TEXT_FLAG_CAP_SENTENCES or InputType.TYPE_TEXT_FLAG_AUTO_CORRECT
        }
        val accion = if (tipo == 1) EditorInfo.IME_ACTION_SEND else EditorInfo.IME_ACTION_DONE
        // Sin la pantalla completa del teclado (acostado taparía la app), y sin que el teclado aprenda de lo que
        // se escribe en un chat cifrado (sigue sugiriendo con su diccionario).
        val opciones = accion or EditorInfo.IME_FLAG_NO_FULLSCREEN or EditorInfo.IME_FLAG_NO_EXTRACT_UI or
            EditorInfo.IME_FLAG_NO_PERSONALIZED_LEARNING
        setImeEditorInfoFields(clase, accion, opciones)
        getSystemService(InputMethodManager::class.java).restartInput(mSurfaceView)
    }

    /** ¿Hay permiso del micrófono? Si no, lo pide y contesta `false`: la respuesta llega a `Nativo.alPermiso`. */
    fun pedirMicrofono(): Boolean {
        if (checkSelfPermission(Manifest.permission.RECORD_AUDIO) == PackageManager.PERMISSION_GRANTED) return true
        runOnUiThread { requestPermissions(arrayOf(Manifest.permission.RECORD_AUDIO), PEDIDO_MICROFONO) }
        return false
    }

    override fun onRequestPermissionsResult(requestCode: Int, permissions: Array<out String>, grantResults: IntArray) {
        super.onRequestPermissionsResult(requestCode, permissions, grantResults)
        if (requestCode == PEDIDO_MICROFONO) {
            Nativo.alPermiso(grantResults.firstOrNull() == PackageManager.PERMISSION_GRANTED)
        }
    }

    /** Los íconos de las barras del sistema: oscuros sobre un tema claro (`claras`), claros sobre uno oscuro. */
    fun barrasClaras(claras: Boolean) = runOnUiThread {
        WindowCompat.getInsetsController(window, window.decorView).apply {
            isAppearanceLightStatusBars = claras
            isAppearanceLightNavigationBars = claras
        }
    }

    /** Un zumbido: tres golpes cortos. */
    fun vibrar() = runOnUiThread {
        val vibrador = getSystemService(Vibrator::class.java) ?: return@runOnUiThread
        if (vibrador.hasVibrator()) {
            vibrador.vibrate(VibrationEffect.createWaveform(longArrayOf(0, 70, 60, 70, 60, 120), -1))
        }
    }

    /** La app al fondo, abierta (como el botón de inicio): sigue leyendo la cadena mientras Android la deje. */
    fun alFondo() = runOnUiThread { moveTaskToBack(true) }

    private companion object {
        const val PEDIDO_MICROFONO = 1
        // ClipDescription.EXTRA_IS_SENSITIVE (API 33), por su nombre: en las anteriores no hace nada.
        const val EXTRA_SENSIBLE = "android.content.extra.IS_SENSITIVE"
    }
}
