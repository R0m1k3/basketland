
# kotlinx.serialization : garder les sérialiseurs générés des modèles.
-keepattributes *Annotation*, InnerClasses
-keepclassmembers @kotlinx.serialization.Serializable class app.basketland.** {
    *** Companion;
    kotlinx.serialization.KSerializer serializer(...);
}
-keep,includedescriptorclasses class app.basketland.**$$serializer { *; }
# OkHttp : dépendances optionnelles absentes sur Android.
-dontwarn org.conscrypt.**
-dontwarn org.bouncycastle.**
-dontwarn org.openjsse.**
# Décodeur audio FFmpeg : chargé par son nom. S'il était renommé, le son repasserait sans prévenir par le décodeur de la TV.
-keep class androidx.media3.decoder.ffmpeg.** { *; }
