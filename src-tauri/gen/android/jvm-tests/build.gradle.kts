// Tests on this computer's JVM of the parts of the Android app that don't use
// Android: the uploads to Google Drive (`driveupload`), with a mock Drive, and the
// questions for permission to use a USB mic (`usb`). A build of its own, because
// the app's build needs the signing key and files that Tauri generates.
//
//   sh src-tauri/gen/android/gradlew -p src-tauri/gen/android/jvm-tests test
//
// -Prounds=500 repeats the tests that use two threads more often.

plugins {
    kotlin("jvm") version "2.2.10"
}

repositories {
    mavenCentral()
}

kotlin {
    for (part in listOf("driveupload", "usb")) {
        sourceSets["main"].kotlin.srcDir("../app/src/main/java/com/oversample/app/$part")
    }
}

dependencies {
    // The version in app/build.gradle.kts.
    implementation("com.squareup.okhttp3:okhttp:5.4.0")
    // Android has these classes built in.
    implementation("org.json:json:20261213")
    testImplementation("com.squareup.okhttp3:mockwebserver3:5.4.0")
    testImplementation("junit:junit:4.13.2")
}

tasks.test {
    val cases = file("../../../../src/cloud/rules/upload_cases.json")
    inputs.file(cases)
    systemProperty("uploadCases", cases.path)
    systemProperty("rounds", providers.gradleProperty("rounds").getOrElse("40"))
    testLogging { exceptionFormat = org.gradle.api.tasks.testing.logging.TestExceptionFormat.FULL }
}
