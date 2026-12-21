package app.droplink.android.di

import android.content.Context
import app.droplink.corebridge.CoreBridge
import app.droplink.corebridge.JniCoreBridge
import app.droplink.corebridge.NsdDiscoveryManager
import dagger.Module
import dagger.Provides
import dagger.hilt.InstallIn
import dagger.hilt.android.qualifiers.ApplicationContext
import dagger.hilt.components.SingletonComponent
import javax.inject.Singleton

@Module
@InstallIn(SingletonComponent::class)
object AppModule {

    @Provides
    @Singleton
    fun provideCoreBridge(): CoreBridge = JniCoreBridge()

    @Provides
    @Singleton
    fun provideNsdDiscoveryManager(
        @ApplicationContext ctx: Context,
        core: CoreBridge,
    ): NsdDiscoveryManager = NsdDiscoveryManager(ctx, core)
}
