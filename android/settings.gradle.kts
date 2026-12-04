pluginManagement {
    repositories {
        google {
            content {
                includeGroupByRegex("com\\.android.*")
                includeGroupByRegex("com\\.google.*")
                includeGroupByRegex("androidx.*")
            }
        }
        // Google's mirror of Maven Central comes first: Maven Central
        // rate-limits shared CI addresses (HTTP 429), which failed hosted
        // builds whose Gradle cache had been evicted. Maven Central stays
        // the fallback for anything the mirror does not have yet.
        maven("https://maven-central.storage-download.googleapis.com/maven2/")
        mavenCentral()
        gradlePluginPortal()
    }
}

dependencyResolutionManagement {
    repositoriesMode.set(RepositoriesMode.FAIL_ON_PROJECT_REPOS)
    repositories {
        google()
        // As above: Google's mirror of Maven Central, then Maven Central.
        maven("https://maven-central.storage-download.googleapis.com/maven2/")
        mavenCentral()
    }
}

rootProject.name = "SheprdAndroid"

include(":core-tunnel")
include(":core-model")
include(":core-nearby")
include(":core-relay")
include(":core-terminal")
include(":core-github")
include(":core-voice")
include(":core-fleet-log")
include(":app")
