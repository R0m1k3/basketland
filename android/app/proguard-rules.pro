# Méthodes appelées depuis le JavaScript du site (pont `BasketLandApp`).
-keepclassmembers class app.basketland.WebBridge {
    @android.webkit.JavascriptInterface <methods>;
}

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
