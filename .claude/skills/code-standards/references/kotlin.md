# Kotlin / Android Standards

Verified: 2026-12-20

| Item | Version | Source |
| --- | --- | --- |
| Kotlin | 2.5.0 | https://kotlinlang.org/docs/releases.html |
| Android Gradle Plugin | 9.5 (Gradle 9.6+, JDK 17+, built-in Kotlin) | https://developer.android.com/build/releases/gradle-plugin |
| ktlint | 2.0.0 (CLI; JAR targets Java 17, native binaries for Linux/macOS/Windows) | https://github.com/ktlint/ktlint/releases |
| Android Lint | bundled with AGP | https://developer.android.com/studio/write/lint |
| Compose naming | API guidelines | https://github.com/androidx/androidx/blob/androidx-main/compose/docs/compose-api-guidelines.md |
| Kotlin coding conventions | current | https://kotlinlang.org/docs/coding-conventions.html |

> **detekt** is not used yet: its stable 1.23.x line is built on Kotlin 2.0 and lags current
> compilers, and 2.0 is still alpha. Revisit when detekt 2.0 is stable.

## Tooling

- Gradle Kotlin DSL (`*.gradle.kts`), versions in `gradle/libs.versions.toml`, Gradle wrapper
  committed (including `gradle/wrapper/gradle-wrapper.jar`; CI validates it).
- AGP 9+ compiles Kotlin itself: do not apply `org.jetbrains.kotlin.android`. Compose still
  needs `org.jetbrains.kotlin.plugin.compose`.
- Module build file:

```kotlin
android {
    compileOptions {
        sourceCompatibility = JavaVersion.VERSION_17
        targetCompatibility = JavaVersion.VERSION_17
    }
    buildTypes {
        release {
            isMinifyEnabled = true
            isShrinkResources = true
            proguardFiles(getDefaultProguardFile("proguard-android-optimize.txt"), "proguard-rules.pro")
        }
    }
    lint {
        warningsAsErrors = true
        abortOnError = true
    }
}

kotlin {
    compilerOptions {
        allWarningsAsErrors = true
    }
}
```

  Legacy code that cannot pass Lint yet gets a `lint-baseline.xml` (`lint { baseline = file(...) }`)
  and ratchets down; new code never adds to it.

- **ktlint** formats and lints; its settings live in `.editorconfig` at the project root:

```ini
root = true

[*.{kt,kts}]
ktlint_code_style = ktlint_official
ktlint_function_naming_ignore_when_annotated_with = Composable
```

- Install ktlint pinned into `.tools/bin/` (gitignored). Use the native binary
  for your OS or the JAR (needs Java 17), and verify `ktlint.asc` with the key from the ktlint
  install docs, as the CI step does.

## Project Layout

- Single-activity Compose app: `app/src/main/kotlin/<package>/` with `ui/<feature>/`
  (screen + `ViewModel` exposing `StateFlow`), `data/` (repositories, data sources) and a thin
  `MainActivity`.
- Unit tests in `src/test`, instrumented and Compose UI tests in `src/androidTest`.

## Naming

- `@Composable` UI functions are PascalCase nouns (`CallList()`). Composables that return a
  value are camelCase; those that `remember` and return a mutable object start with `remember`
  (`rememberCallState()`).

## Security Specifics

- Everything in the APK is extractable: `BuildConfig` fields, `res/values`, assets and values
  injected from `local.properties`. Secrets stay on a backend.
- Signing keystores and their passwords stay out of the repo (`*.jks`/`*.keystore` are
  gitignored); CI injects them from secrets.
- Tokens and credentials: Android Keystore keys plus DataStore for the encrypted value. Do not
  add `androidx.security:security-crypto` (`EncryptedSharedPreferences`, `MasterKey`): all its
  APIs are deprecated since 1.1.0.
- Cleartext traffic stays disabled. If a LAN server must be reached over HTTP, allow it in
  `network_security_config.xml` with a `domain-config` for that host only, never in
  `base-config`.
- Components are `android:exported="false"` unless another app must start them; exported
  ones validate every Intent extra. `PendingIntent`s use `FLAG_IMMUTABLE`.
- SQL through Room `@Query` bind parameters or `selectionArgs`.
- WebView: JavaScript off unless required; no `addJavascriptInterface` on untrusted content.
- Never log personal data (phone numbers, names, contacts), including in debug builds.
- Request the minimum permissions at the point of use.

## Testing

- JUnit with `kotlinx-coroutines-test` for ViewModels and repositories; fakes over mocks.

## Checklist

- [ ] `./gradlew lint test` passes.
- [ ] Release build has R8 enabled and no secrets in `BuildConfig` or resources.
