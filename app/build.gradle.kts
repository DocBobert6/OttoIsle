import java.net.URL
import java.security.MessageDigest
import java.util.zip.ZipFile

plugins {
    alias(libs.plugins.android.application)
    alias(libs.plugins.kotlin.android)
    alias(libs.plugins.kotlin.compose)
}

// Reads a value from the environment first, then from a Gradle property
// (command line -P, gradle.properties, or local.properties).
private fun envOrProperty(name: String): String? =
    System.getenv(name)?.takeIf { it.isNotBlank() }
        ?: (project.findProperty(name) as? String)?.takeIf { it.isNotBlank() }

android {
    namespace = "app.otto.isle"
    compileSdk = 36
    ndkVersion = "28.2.13676358"

    defaultConfig {
        applicationId = "app.otto.isle"
        minSdk = 31
        targetSdk = 36
        versionCode = 5
        versionName = "0.3.1"

        ndk {
            // Pixel 10a is arm64; x86_64 covers the emulator.
            abiFilters += listOf("arm64-v8a", "x86_64")
        }
    }

    // The release signing config exists only when all four values are
    // present. CI restores the keystore from the KEYSTORE_BASE64 secret
    // and sets KEYSTORE_PATH; the keystore itself is never in the repo.
    val keystorePath = envOrProperty("KEYSTORE_PATH")
    val keystorePassword = envOrProperty("KEYSTORE_PASSWORD")
    val keyAlias = envOrProperty("KEY_ALIAS")
    val keyPassword = envOrProperty("KEY_PASSWORD")

    signingConfigs {
        if (keystorePath != null && keystorePassword != null &&
            keyAlias != null && keyPassword != null
        ) {
            create("release") {
                storeFile = file(keystorePath)
                storePassword = keystorePassword
                this.keyAlias = keyAlias
                this.keyPassword = keyPassword
            }
        }
    }

    buildTypes {
        release {
            isMinifyEnabled = false
            isShrinkResources = false
            signingConfig = signingConfigs.findByName("release")
        }
        debug {
            isMinifyEnabled = false
        }
    }

    compileOptions {
        sourceCompatibility = JavaVersion.VERSION_17
        targetCompatibility = JavaVersion.VERSION_17
    }

    kotlinOptions {
        jvmTarget = "17"
    }

    buildFeatures {
        compose = true
        buildConfig = true
    }

    testOptions {
        unitTests.isIncludeAndroidResources = true
    }
}

dependencies {
    implementation(libs.androidx.core.ktx)
    implementation(libs.androidx.activity.compose)
    implementation(platform(libs.compose.bom))
    implementation(libs.compose.ui)
    implementation(libs.compose.material3)
    // UniFFI-generated Kotlin calls Rust through JNA. This MUST be the
    // @aar, not the plain jar (Otto P0 lesson — the jar crashed on launch
    // on a real device because it carries no Android libjnidispatch.so).
    implementation("net.java.dev.jna:jna:${libs.versions.jna.get()}@aar")

    testImplementation(libs.junit)
    testImplementation(libs.robolectric)
    testImplementation(libs.androidx.test.core)
    testImplementation(libs.androidx.test.junit)
}

// ---- Rust core (cargo-ndk + UniFFI) ---------------------------------------
// scripts/build-rust.sh does three things, in order:
//   1. cargo build --release -p android-compat (host .so, for bindgen)
//   2. uniffi-bindgen generate --language kotlin (Kotlin bindings)
//   3. cargo ndk build --release                 (Android .so per ABI)
// It runs before compilation so the generated Kotlin and the .so files are
// present for every variant. The Rust build is release-mode for both Gradle
// variants: one code path, deterministic output.
val rustJniLibsDir = layout.buildDirectory.dir("rustJniLibs")
val uniffiGenDir = layout.buildDirectory.dir("generated/source/uniffi")

tasks.register<Exec>("buildRustCore") {
    description = "Builds the Rust core (host lib + UniFFI Kotlin + Android .so files)"
    group = "build"
    workingDir = rootProject.projectDir
    commandLine(
        "bash", "scripts/build-rust.sh",
        rustJniLibsDir.get().asFile.absolutePath,
        uniffiGenDir.get().asFile.absolutePath,
    )
}

// ---- Satoshi font (ITF Free Font License) ---------------------------------
// The .otf files are NEVER committed to the repo: the ITF Free Font License
// forbids redistribution through a repository. The build downloads the
// official kit from Fontshare at build time, extracts Satoshi-Regular and
// Satoshi-Medium, verifies each by SHA-256, and stages them as generated
// font resources (build/generated/res/satoshi/font/). A hash mismatch fails
// the build. The font ships as the embedded default only — never a named,
// selectable option, and the name never appears in user-visible UI.
val satoshiGenResDir = layout.buildDirectory.dir("generated/res/satoshi")
val satoshiRegularSha256 = "711c6243cdc5431f9cc966e4de18bfb940365bad81acffd1e7948dbe3f254386"
val satoshiMediumSha256 = "93330866d109f6b2e298748958ec6fa4010cacef586783f281a0b268cab7fc6e"

tasks.register("downloadSatoshiFonts") {
    description = "Downloads the official Satoshi kit from Fontshare, verifies SHA-256, stages font resources"
    group = "build"
    doLast {
        val fontDir = satoshiGenResDir.get().asFile.resolve("font")
        fontDir.mkdirs()
        val zipFile = layout.buildDirectory.file("tmp/satoshi/satoshi.zip").get().asFile
        zipFile.parentFile.mkdirs()
        URL("https://api.fontshare.com/v2/fonts/download/satoshi").openStream().use { input ->
            zipFile.outputStream().use { output -> input.copyTo(output) }
        }
        val wanted = mapOf(
            "Satoshi_Complete/Fonts/OTF/Satoshi-Regular.otf" to
                ("satoshi_regular.otf" to satoshiRegularSha256),
            "Satoshi_Complete/Fonts/OTF/Satoshi-Medium.otf" to
                ("satoshi_medium.otf" to satoshiMediumSha256),
        )
        val digest = MessageDigest.getInstance("SHA-256")
        ZipFile(zipFile).use { zip ->
            for ((entryName, target) in wanted) {
                val (fileName, expectedSha) = target
                val entry = zip.getEntry(entryName)
                    ?: throw GradleException("Satoshi kit is missing $entryName")
                val bytes = zip.getInputStream(entry).readAllBytes()
                val actualSha = digest.digest(bytes).joinToString("") { "%02x".format(it) }
                if (!actualSha.equals(expectedSha, ignoreCase = true)) {
                    throw GradleException(
                        "SHA-256 mismatch for $entryName: " +
                            "expected $expectedSha, got $actualSha",
                    )
                }
                fontDir.resolve(fileName).writeBytes(bytes)
            }
        }
    }
}

tasks.named("preBuild") {
    dependsOn("buildRustCore", "downloadSatoshiFonts")
}

android {
    sourceSets {
        getByName("main") {
            java.srcDirs(uniffiGenDir.get().asFile)
            jniLibs.srcDirs(rustJniLibsDir.get().asFile)
            res.srcDirs(satoshiGenResDir.get().asFile)
        }
    }
}
