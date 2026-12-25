// Tests of the Android app's uploads to Google Drive (`driveupload`, which does
// not use Android) on this computer's JVM, with a mock Drive. A build of its own,
// because the app's build needs the signing key and files that Tauri generates.
//
//   sh src-tauri/gen/android/gradlew -p src-tauri/gen/android/drive-upload-tests test
//
// -Prounds=500 repeats the tests that use two threads more often.

plugins {
    kotlin("jvm") version "2.2.10"
}

repositories {
    mavenCentral()
}

kotlin {
    sourceSets["main"].kotlin.srcDir("../app/src/main/java/com/oversample/app/driveupload")
}

dependencies {
    // The version in app/build.gradle.kts.
    implementation("com.squareup.okhttp3:okhttp:5.5.1")
    // Android has these classes built in.
    implementation("org.json:json:20261213")
    testImplementation("com.squareup.okhttp3:mockwebserver3:5.5.1")
    testImplementation("junit:junit:4.13.2")
}

tasks.test {
    val cases = file("../../../../src/cloud/rules/upload_cases.json")
    inputs.file(cases)
    systemProperty("uploadCases", cases.path)
    systemProperty("rounds", providers.gradleProperty("rounds").getOrElse("40"))
    testLogging { exceptionFormat = org.gradle.api.tasks.testing.logging.TestExceptionFormat.FULL }
}
