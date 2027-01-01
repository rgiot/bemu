import java.util.zip.GZIPOutputStream

plugins {
    id("com.android.application")
    id("org.jetbrains.kotlin.android")
    id("org.jetbrains.kotlin.plugin.compose")
}

android {
    namespace = "org.bemu.droid"
    compileSdk = 35

    defaultConfig {
        applicationId = "org.bemu.droid"
        minSdk = 26
        targetSdk = 35
        versionCode = 1000001
        versionName = "1.0.0-rc1"
        // (that line is the release's: a build between two releases is named by its commit)
        versionName = builtTag().ifEmpty { builtCommit().take(8).ifEmpty { "unknown build" } }
        buildConfigField("String", "COMMIT", "\"${builtCommit()}\"")
        buildConfigField("String", "TAG", "\"${builtTag()}\"")
        ndk {
            // the ABIs rust/build-android.sh builds (BEMU_ABIS to change them)
            abiFilters += abis()
        }
    }

    signingConfigs {
        // a release key from the environment (CI secrets), else the debug key
        val keystore = System.getenv("ANDROID_KEYSTORE_FILE")
        if (keystore != null && file(keystore).exists()) {
            create("release") {
                storeFile = file(keystore)
                storePassword = System.getenv("ANDROID_KEYSTORE_PASSWORD")
                keyAlias = System.getenv("ANDROID_KEY_ALIAS")
                keyPassword = System.getenv("ANDROID_KEY_PASSWORD")
            }
        }
    }

    buildTypes {
        debug {
            // Optional isolated install for local device debugging.
            providers.gradleProperty("bemuDebugApplicationIdSuffix").orNull?.let {
                applicationIdSuffix = it
            }
        }
        release {
            isMinifyEnabled = true
            proguardFiles(getDefaultProguardFile("proguard-android-optimize.txt"), "proguard-rules.pro")
            signingConfig = signingConfigs.findByName("release") ?: signingConfigs.getByName("debug")
        }
    }

    compileOptions {
        sourceCompatibility = JavaVersion.VERSION_17
        targetCompatibility = JavaVersion.VERSION_17
    }

    buildFeatures {
        compose = true
        buildConfig = true
    }

    // the games the app knows: the list the scripts of games/ and their pictures go with
    sourceSets["main"].assets.srcDir("../../games/list")

    testOptions {
        unitTests.isReturnDefaultValues = true
    }

    androidResources {
        // the licences' inventory is gzipped already
        noCompress += "gzip"
    }

    // an APK per ABI (arm64 alone is about half the size) besides the universal one; Google Play
    // gets the bundle (bundleRelease), which it splits itself
    splits {
        abi {
            isEnable = true
            reset()
            include(*abis().toTypedArray())
            isUniversalApk = true
        }
    }

    packaging {
        jniLibs {
            // the libraries are already stripped (Cargo's release profile)
            keepDebugSymbols += "**/*.so"
        }
    }
}

kotlin {
    compilerOptions {
        jvmTarget.set(org.jetbrains.kotlin.gradle.dsl.JvmTarget.JVM_17)
    }
}

fun abis(): List<String> =
    (System.getenv("BEMU_ABIS") ?: "arm64-v8a x86_64").split(" ", ",").filter { it.isNotBlank() }

// The emulator, in Rust: libbemu_droid.so for each ABI, in src/main/jniLibs (skipped with
// -PskipCargo when the libraries were built beforehand).
val cargoBuild by tasks.registering(Exec::class) {
    description = "Builds the emulator's native library (rust/build-android.sh)"
    workingDir = rootProject.file("rust")
    commandLine(listOf("./build-android.sh") + abis())
    onlyIf { !project.hasProperty("skipCargo") }
}

// The inventory of the third-party licences (tools/licenses.py), gzipped: a tenth of its 1.6 MB,
// named .gzip (the Android build would unpack a .gz asset into the APK),
// decompressed when the app starts (Licences.kt).
val compressLicences by tasks.registering {
    description = "Gzips crates/bemu-ui/licenses.json"
    val source = rootProject.file("../crates/bemu-ui/licenses.json")
    val target = layout.buildDirectory.file("licences/licenses.json.gzip")
    inputs.file(source)
    outputs.file(target)
    doLast {
        val out = target.get().asFile
        out.parentFile.mkdirs()
        GZIPOutputStream(out.outputStream()).use { it.write(source.readBytes()) }
    }
}

// The licences shown by Settings > Licences, and shipped with the APK: bemu's notice, its licences
// (the app is GPL-3.0: it links the HxC library) and the third-party inventory.
val copyLicences by tasks.registering(Copy::class) {
    description = "Copies NOTICE.md, the licences and the gzipped inventory into the assets"
    from(rootProject.file("..")) {
        include("NOTICE.md", "LICENSE-MIT", "LICENSE-APACHE", "LICENSE-GPL-3.0")
    }
    from(compressLicences)
    into(layout.projectDirectory.dir("src/main/assets"))
}

tasks.named("preBuild") {
    dependsOn(cargoBuild, copyLicences)
}

dependencies {
    val composeBom = platform("androidx.compose:compose-bom:2025.06.00")
    implementation(composeBom)
    implementation("androidx.core:core-ktx:1.16.0")
    implementation("androidx.activity:activity-compose:1.10.1")
    implementation("androidx.compose.ui:ui")
    implementation("androidx.compose.foundation:foundation")
    implementation("androidx.compose.material3:material3")

    testImplementation("junit:junit:4.13.2")
    // the real org.json for the JVM tests (android.jar only has stubs)
    testImplementation("org.json:json:20240303")
}

/** What git answers, empty without it. */
fun git(vararg args: String): String = runCatching {
    providers.exec { commandLine("git", *args); isIgnoreExitValue = true }.standardOutput.asText.get().trim()
}.getOrDefault("")

/** The commit built: what the run says (a pull request has a merge checked out), else git. */
fun builtCommit(): String = providers.environmentVariable("BEMU_BUILT_FROM").orNull?.ifEmpty { null } ?: git("rev-parse", "HEAD")

/** The tag of the version that commit is (`v1.0.0`, not `latest`), else empty. */
fun builtTag(): String {
    val run = providers.environmentVariable("GITHUB_REF").orNull.orEmpty().removePrefix("refs/tags/")
    val here = if (builtCommit() == git("rev-parse", "HEAD")) git("tag", "--points-at", "HEAD", "--sort=-version:refname").lines() else emptyList()
    return (listOf(run) + here).firstOrNull { Regex("v\\d.*").matches(it) }.orEmpty()
}
