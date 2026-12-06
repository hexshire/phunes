// Phunes para Android: la app de escritorio (egui) empaquetada como APK. La parte de Rust la compila
// `instalar.sh` (cargo-ndk) y la deja en build/rust/jniLibs; Gradle la mete en la APK junto con
// GameActivity y el poco Kotlin de src/main/kotlin.
pluginManagement {
    repositories {
        google()
        mavenCentral()
        gradlePluginPortal()
    }
}

dependencyResolutionManagement {
    repositoriesMode.set(RepositoriesMode.FAIL_ON_PROJECT_REPOS)
    repositories {
        google()
        mavenCentral()
    }
}

rootProject.name = "phunes"
