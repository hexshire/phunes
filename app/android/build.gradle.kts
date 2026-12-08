// La APK de Phunes. Un solo proyecto: la Activity (Kotlin, sobre GameActivity) y la biblioteca de Rust
// (libphunes_app.so, que deja `instalar.sh` en build/rust/jniLibs). Sin tienda: cada uno la compila y la
// firma con su propia clave (`instalar.sh --crear-clave`) o, sin ella, con la de debug de su máquina
// (~/.android/debug.keystore, que Gradle crea si falta).
plugins {
    id("com.android.application") version "9.5.3"
}

// La versión es la de la app de escritorio (VERSION_APP en cliente/src/motor.rs): 6.6.0 → 60600.
val versionApp: String = Regex("""pub const VERSION_APP: &str = "([0-9.]+)";""")
    .find(file("../../cliente/src/motor.rs").readText())
    ?.groupValues?.get(1)
    ?: error("cannot read VERSION_APP from cliente/src/motor.rs")
val codigoVersion: Int = versionApp.split(".").map(String::toInt).let { (a, b, c) -> a * 10000 + b * 100 + c }

// La clave propia, si `instalar.sh` la encontró: el archivo (PKCS12, alias "phunes") y su contraseña, que
// llegan por el entorno (la contraseña no se guarda en ningún archivo).
val clavePropia: String? = System.getenv("PHUNES_CLAVE")?.takeIf { it.isNotEmpty() }

android {
    namespace = "io.github.hexshire.phunes"
    compileSdk = 36

    defaultConfig {
        applicationId = "io.github.hexshire.phunes"
        // AAudio (las notas de voz, por cpal) pide la 26.
        minSdk = 26
        targetSdk = 36
        versionCode = codigoVersion
        versionName = versionApp
    }

    signingConfigs {
        if (clavePropia != null) {
            create("propia") {
                storeFile = file(clavePropia)
                storeType = "PKCS12"
                storePassword = System.getenv("PHUNES_CLAVE_CONTRASENA")
                keyAlias = "phunes"
                keyPassword = System.getenv("PHUNES_CLAVE_CONTRASENA")
                // La firma v3 deja rotar la clave más adelante (Android 9 o más nuevo) sin desinstalar.
                enableV3Signing = true
            }
        }
    }

    buildTypes {
        // La que instala el script: sin depurar (nadie entra a lo guardado con `run-as`) y firmada con la
        // clave propia o, sin ella, con la de debug de esta máquina.
        getByName("release") {
            isMinifyEnabled = false
            signingConfig = signingConfigs.findByName("propia") ?: signingConfigs.getByName("debug")
        }
    }

    sourceSets {
        getByName("main") {
            jniLibs.directories.add("build/rust/jniLibs")
        }
    }

    compileOptions {
        sourceCompatibility = JavaVersion.VERSION_17
        targetCompatibility = JavaVersion.VERSION_17
    }
}

dependencies {
    // La versión que pide android-activity 0.6 (el lado de C de GameActivity va compilado adentro de la
    // biblioteca de Rust: tienen que coincidir).
    implementation("androidx.games:games-activity:4.4.0")
    implementation("androidx.appcompat:appcompat:1.7.1")
    implementation("androidx.core:core:1.17.0")
}
