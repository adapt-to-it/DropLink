package app.droplink.android

import android.app.Application
import dagger.hilt.android.HiltAndroidApp

@HiltAndroidApp
class DropLinkApp : Application() {
    // boot() del core è triggerato da MainActivity.onCreate dopo che
    // setActivityProvider è stato registrato — altrimenti il livello 0
    // (parallelo cert+settings+perms) parte prima che l'Activity esista
    // e PermissionsManager.requestBootPermissions() viene skippato.
}
