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
        versionCode = (project.findProperty("xingyuVersionCode") as String?)?.toIntOrNull() ?: 1040599
        versionName = (project.findProperty("xingyuVersionName") as String?)?.takeIf { it.isNotBlank() } ?: "1.4.5"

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

// CI06 + AND01: Enforce staged built-in voice models + non-hidden SHA-256 manifests (AAPT2 strips dotfiles!) on Release builds while keeping Debug unblocked.
val verifyBuiltinVoiceAssets = tasks.register("verifyBuiltinVoiceAssets") {
    group = "verification"
    description = "Verifies bundled built-in voice models and xingyu_manifest.sha256 integrity before Release packaging."
    val modelsRoot = project.file("src/main/assets/voice_builtin/models")
    doLast {
        val requiredModels = listOf("base_zh", "base_en", "base_ja")
        val problems = mutableListOf<String>()
        for (modelId in requiredModels) {
            val dir = File(modelsRoot, modelId)
            val manifest = File(dir, "xingyu_manifest.sha256")
            if (!dir.isDirectory) {
                problems.add("$modelId (missing directory)")
                continue
            }
            if (!manifest.isFile || manifest.length() == 0L) {
                problems.add("$modelId (missing xingyu_manifest.sha256)")
                continue
            }
            val rootCanon = dir.canonicalFile.path.trimEnd(File.separatorChar)
            val rootPrefix = rootCanon + File.separator
            val expectedSizes = LinkedHashMap<String, Long>()
            var manifestProblem: String? = null
            for (rawLine in manifest.readLines(Charsets.UTF_8)) {
                val trimmed = rawLine.trim()
                if (trimmed.isEmpty() || trimmed.startsWith("#")) continue
                val parts = trimmed.split(" ", limit = 3)
                if (parts.size != 3) {
                    manifestProblem = "malformed manifest line '$trimmed'"
                    break
                }
                val sz = parts[0].toLongOrNull()
                val sha = parts[1]
                val rel = parts[2]
                if (sz == null || sz < 0L || sha.length != 64 || !sha.all { it in '0'..'9' || it in 'a'..'f' || it in 'A'..'F' }) {
                    manifestProblem = "invalid size/sha256 on '$trimmed'"
                    break
                }
                if (rel.isEmpty() || rel.startsWith("/") || rel.contains('\\') ||
                    rel.split('/').any { it.isEmpty() || it == "." || it == ".." }
                ) {
                    manifestProblem = "invalid relative path '$rel'"
                    break
                }
                if (expectedSizes.containsKey(rel)) {
                    manifestProblem = "duplicate manifest entry '$rel'"
                    break
                }
                val target = File(dir, rel).canonicalFile
                if (!target.path.startsWith(rootPrefix) || !target.isFile) {
                    manifestProblem = "missing manifest target '$rel'"
                    break
                }
                if (target.length() != sz) {
                    manifestProblem = "size mismatch for '$rel' (expected $sz, actual ${target.length()})"
                    break
                }
                expectedSizes[rel] = sz
            }
            if (manifestProblem != null) {
                problems.add("$modelId ($manifestProblem)")
                continue
            }
            if (expectedSizes.isEmpty()) {
                problems.add("$modelId (empty xingyu_manifest.sha256)")
                continue
            }
            val manifestCanon = manifest.canonicalFile.path
            val actualRelPaths = LinkedHashSet<String>()
            var actualEscape = false
            for (f in dir.walkTopDown()) {
                if (!f.isFile) continue
                val canon = f.canonicalFile.path
                if (canon == manifestCanon) continue
                if (!canon.startsWith(rootPrefix)) {
                    actualEscape = true
                    break
                }
                val rel = canon.removePrefix(rootPrefix).replace(File.separatorChar, '/')
                actualRelPaths.add(rel)
            }
            if (actualEscape || actualRelPaths.size != expectedSizes.size || actualRelPaths != expectedSizes.keys) {
                problems.add(
                    "$modelId (file count/set mismatch: manifest=${expectedSizes.size}, actual=${actualRelPaths.size})"
                )
                continue
            }
            val hasEncoder = dir.walkTopDown().maxDepth(4).any {
                it.isFile && it.length() > 0L && it.name.startsWith("encoder") &&
                    (it.name.endsWith(".ort") || it.name.endsWith(".onnx"))
            }
            val hasDecoder = dir.walkTopDown().maxDepth(4).any {
                it.isFile && it.length() > 0L && it.name.startsWith("decoder") &&
                    (it.name.endsWith(".ort") || it.name.endsWith(".onnx"))
            }
            val hasTokens = dir.walkTopDown().maxDepth(4).any {
                it.isFile && it.length() > 0L && it.name == "tokens.txt"
            }
            if (!hasEncoder || !hasDecoder || !hasTokens) {
                problems.add("$modelId (incomplete encoder/decoder/tokens.txt)")
            }
        }
        if (problems.isNotEmpty()) {
            throw GradleException(
                "Release build requires staged built-in voice models under ${modelsRoot.absolutePath}. " +
                    "Invalid/missing: ${problems.joinToString(", ")}. " +
                    "Run scripts/stage_voice_builtin.ps1 -Platform android (or bash scripts/stage_voice_builtin.sh android) before assembleRelease."
            )
        }
    }
}

tasks.named("preBuild") {
    dependsOn(syncLegalAssets)
}

tasks.matching { it.name == "mergeReleaseAssets" || it.name == "assembleRelease" }.configureEach {
    dependsOn(verifyBuiltinVoiceAssets)
}

dependencies {
    implementation("androidx.core:core-ktx:1.15.0")
    implementation("androidx.appcompat:appcompat:1.7.0")
    implementation("com.google.android.material:material:1.12.0")
    implementation(files(sherpaAarFile))
}
