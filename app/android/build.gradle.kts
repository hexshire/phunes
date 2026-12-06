// La APK de Phunes. Un solo proyecto: la Activity (Kotlin, sobre GameActivity) y la biblioteca de Rust
// (libphunes_app.so, que deja `instalar.sh` en build/rust/jniLibs). Sin tienda: cada uno la compila y la
// firma con su clave de debug local (~/.android/debug.keystore, que Gradle crea si falta).
plugins {
    id("com.android.application") version "9.5.3"
}

// La versión es la de la app de escritorio (VERSION_APP en cliente/src/motor.rs): 6.6.0 → 60600.
val versionApp: String = Regex("""pub const VERSION_APP: &str = "([0-9.]+)";""")
    .find(file("../../cliente/src/motor.rs").readText())
    ?.groupValues?.get(1)
    ?: error("cannot read VERSION_APP from cliente/src/motor.rs")
val codigoVersion: Int = versionApp.split(".").map(String::toInt).let { (a, b, c) -> a * 10000 + b * 100 + c }

// El ícono: el PNG de la app de escritorio (app/recursos/icono), copiado como mipmap.
val icono = tasks.register<Copy>("icono") {
    from("../recursos/icono/icon_256x256.png")
    into(layout.buildDirectory.dir("icono/mipmap-xxxhdpi"))
    rename { "ic_launcher.png" }
}
tasks.named("preBuild") { dependsOn(icono) }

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

    buildTypes {
        // La que instala el script: sin depurar (nadie entra a lo guardado con `run-as`) y firmada con la
        // clave de debug de esta máquina.
        getByName("release") {
            isMinifyEnabled = false
            signingConfig = signingConfigs.getByName("debug")
        }
    }

    sourceSets {
        getByName("main") {
            jniLibs.directories.add("build/rust/jniLibs")
            res.directories.add("build/icono")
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
