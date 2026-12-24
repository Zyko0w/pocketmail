pluginManagement {
    repositories { google(); mavenCentral(); gradlePluginPortal() }
}
dependencyResolutionManagement {
    repositoriesMode = RepositoriesMode.FAIL_ON_PROJECT_REPOS
    repositories {
        google()
        mavenCentral()
        // Vérification des certificats par Android, livrée par rustls (empreinte dans verification-metadata.xml).
        exclusiveContent {
            forRepository {
                maven {
                    url = uri("https://raw.githubusercontent.com/rustls/rustls-platform-verifier/maven-archive/android-release-support/maven/")
                    metadataSources { artifact() }
                }
            }
            filter { includeGroup("org.rustls") }
        }
    }
}
rootProject.name = "PocketMail"
include(":app")
