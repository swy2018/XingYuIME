import java.io.File
import java.net.URI
import java.security.MessageDigest

plugins {
    id("com.android.application")
}

val sherpaAarVersion = "2.0.4"
val sherpaAarUrl =
    "https://github.com/k2-fsa/sherpa-onnx/releases/download/v$sherpaAarVersion/sherpa-onnx-static-link-onnxruntime-$sherpaAarVersion.aar"
val sherpaAarSha256 =
    "0a8a733aeec4da28f0a22375606ee1c7d8b9c7125babd707a9a0d4e3a3975087"
// B02: Cache verified sherpa-onnx AAR outside app/build so `gradle clean assemble*` never deletes it mid-build!
val sherpaAarFile = rootProject.file(".gradle/sherpa-aar/sherpa-onnx-$sherpaAarVersion.aar")

fun verifySha256Hex(file: File, expected: String): Boolean {
    if (!file.isFile) return false
    val md = MessageDigest.getInstance("SHA-256")
    file.inputStream().use { ins ->
        val buf = ByteArray(64 * 1024)
        while (true) {
            val n = ins.read(buf)
            if (n <= 0) break
            md.update(buf, 0, n)
        }
    }
    return md.digest().joinToString("") { "%02x".format(it) }.equals(expected, ignoreCase = true)
}

if (!verifySha256Hex(sherpaAarFile, sherpaAarSha256)) {
    sherpaAarFile.parentFile.mkdirs()
    val tmp = File(sherpaAarFile.parentFile, "${sherpaAarFile.name}.part")
    URI(sherpaAarUrl).toURL().openStream().use { ins ->
        tmp.outputStream().use { out -> ins.copyTo(out) }
    }
    if (!verifySha256Hex(tmp, sherpaAarSha256)) {
        tmp.delete()
        throw GradleException("SHA-256 mismatch for $sherpaAarUrl")
    }
    if (sherpaAarFile.exists()) sherpaAarFile.delete()
    if (!tmp.renameTo(sherpaAarFile)) {
        tmp.copyTo(sherpaAarFile, overwrite = true)
        tmp.delete()
    }
}

android {
    namespace = "com.xingyuime.android"
    compileSdk = 36

    defaultConfig {
        applicationId = "com.xingyuime.android"
        val devSuffix = (project.findProperty("xingyuAppIdSuffix") as String?)?.trim().orEmpty()
        if (devSuffix.isNotEmpty()) {
            applicationIdSuffix = devSuffix
        }
        minSdk = 26
        targetSdk = 36
        versionCode = (project.findProperty("xingyuVersionCode") as String?)?.toIntOrNull() ?: 1040899
        versionName = (project.findProperty("xingyuVersionName") as String?)?.takeIf { it.isNotBlank() } ?: "1.4.8"

        ndk {
            abiFilters += listOf("arm64-v8a")
        }
    }

    buildTypes {
        release {
            isMinifyEnabled = true
            isShrinkResources = true
            proguardFiles(
                getDefaultProguardFile("proguard-android-optimize.txt"),
                "proguard-rules.pro"
            )
        }
    }

    packaging {
        jniLibs {
            // A01: Compress native libs so APK stays well under v1.3.0 updater's 100 MiB hard cap
            // while keeping both libxingyu_ffi.so & libsherpa-onnx-jni.so 16KB ELF LOAD aligned!
            useLegacyPackaging = true
        }
    }

    compileOptions {
        sourceCompatibility = JavaVersion.VERSION_17
        targetCompatibility = JavaVersion.VERSION_17
    }

    sourceSets {
        getByName("main") {
            assets.directories.add(project.file("build/generated/legalAssets").absolutePath)
        }
    }
}

val syncLegalAssets = tasks.register<Copy>("syncLegalAssets") {
    from(rootProject.file("../..")) {
        include("LICENSE", "THIRD_PARTY_NOTICES.md", "PRIVACY.md")
    }
    into(project.file("build/generated/legalAssets"))
}

// Keep Android Release APK compact (~50 MB) so ALL older Android versions (<=v1.4.0 with 100/160 MiB OTA cap)
// auto-update seamlessly; lightweight Track A base voice models are downloaded on demand inside the app.
val verifyNoBundledVoiceModelsInApk = tasks.register("verifyNoBundledVoiceModelsInApk") {
    group = "verification"
    description = "Ensures large voice_builtin model files are NOT packaged into the Android Release APK."
    val voiceBuiltinDir = project.file("src/main/assets/voice_builtin")
    doLast {
        if (voiceBuiltinDir.exists()) {
            val stray = voiceBuiltinDir.walkTopDown().filter { it.isFile }.toList()
            if (stray.isNotEmpty()) {
                throw GradleException(
                    "Android Release APK must NOT bundle voice_builtin assets (${stray.size} files under ${voiceBuiltinDir.absolutePath}). " +
                        "Remove platforms/android/app/src/main/assets/voice_builtin so the APK stays under the in-app OTA limit."
                )
            }
        }
    }
}

tasks.named("preBuild") {
    dependsOn(syncLegalAssets)
}

tasks.matching { it.name == "mergeReleaseAssets" || it.name == "assembleRelease" }.configureEach {
    dependsOn(verifyNoBundledVoiceModelsInApk)
}

dependencies {
    implementation("androidx.core:core-ktx:1.15.0")
    implementation("androidx.appcompat:appcompat:1.7.0")
    implementation("androidx.autofill:autofill:1.1.0")
    implementation("com.google.android.material:material:1.12.0")
    implementation(files(sherpaAarFile))
}
