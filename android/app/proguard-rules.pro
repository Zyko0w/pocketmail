# Appelés depuis Rust par leur nom.
-keep class app.pocket.mail.Core { native <methods>; }
-keep class app.pocket.mail.Host { *** ask(...); }
-keep class org.rustls.platformverifier.** { *; }
