plugins {
    id("com.android.application")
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
        versionCode = (project.findProperty("xingyuVersionCode") as String?)?.toIntOrNull() ?: 1020599
        versionName = (project.findProperty("xingyuVersionName") as String?)?.takeIf { it.isNotBlank() } ?: "1.2.5"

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
            useLegacyPackaging = false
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

tasks.named("preBuild") {
    dependsOn(syncLegalAssets)
}

dependencies {
    implementation("androidx.core:core-ktx:1.15.0")
    implementation("androidx.appcompat:appcompat:1.7.0")
    implementation("com.google.android.material:material:1.12.0")
}
