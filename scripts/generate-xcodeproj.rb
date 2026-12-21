#!/usr/bin/env ruby
# generate-xcodeproj.rb — Genera DropLinkiOS.xcodeproj via xcodeproj gem
#
# Uso: ruby scripts/generate-xcodeproj.rb
#
# Richiede: gem install xcodeproj

require 'xcodeproj'
require 'pathname'
require 'fileutils'

REPO_ROOT  = File.expand_path('..', __dir__)
IOS_DIR    = File.join(REPO_ROOT, 'ios')
PROJ_PATH  = File.join(IOS_DIR, 'DropLinkiOS.xcodeproj')
BUNDLE_ID     = 'it.mabba.DropLink.iOS'
EXT_BUNDLE    = 'it.mabba.DropLink.iOS.ShareExtension'
WIDGET_BUNDLE = 'it.mabba.DropLink.iOS.TransferWidget'
TEAM_ID    = '38C8C426NW'   # Team ID di Marco Abbattista

# ── Crea progetto ────────────────────────────────────────────────────────────

FileUtils.rm_rf(PROJ_PATH)
project = Xcodeproj::Project.new(PROJ_PATH)

# SOURCE_ROOT è IOS_DIR (dove risiede il .xcodeproj)
# new_reference_options permette di specificare sourceTree = SOURCE_ROOT e
# un path relativo rispetto ad esso.

# Aggiunge un file Swift al gruppo e al source build phase del target.
# abs_path: path assoluto del file
# group: gruppo xcodeproj in cui aggiungere la reference
# target: target a cui aggiungere la sorgente
def add_swift_file(project, group, target, abs_path)
  ref = group.new_file(abs_path)
  # Forza sourceTree SOURCE_ROOT e path relativo a IOS_DIR
  rel = Pathname.new(abs_path).relative_path_from(Pathname.new(IOS_DIR)).to_s
  ref.source_tree = 'SOURCE_ROOT'
  ref.path = rel
  target.source_build_phase.add_file_reference(ref)
  ref
end

def add_dir(project, group, target, dir_rel)
  dir_abs = File.join(IOS_DIR, dir_rel)
  return unless Dir.exist?(dir_abs)
  Dir.glob(File.join(dir_abs, '**', '*.swift')).sort.each do |f|
    add_swift_file(project, group, target, f)
  end
end

# ── Gruppi (virtuali — path nil = gruppo senza corrispondenza filesystem) ────

main_group  = project.main_group

def vgroup(parent, name)
  g = parent.new_group(name)
  g.source_tree = '<group>'
  g
end

app_group    = vgroup(main_group, 'App')
core_group   = vgroup(main_group, 'Core')
disc_group   = vgroup(main_group, 'Discovery')
files_group  = vgroup(main_group, 'Files')
vm_group     = vgroup(main_group, 'ViewModels')
views_group  = vgroup(main_group, 'Views')
util_group   = vgroup(main_group, 'Utilities')
ext_group    = vgroup(main_group, 'ShareExtension')
widget_group = vgroup(main_group, 'TransferWidget')
libs_group   = vgroup(main_group, 'Libs')
res_group    = vgroup(main_group, 'Resources')

# ── Target: app principale ───────────────────────────────────────────────────

app_target = project.new_target(:application, 'DropLinkiOS', :ios, '16.0')
app_target.product_name = 'DropLinkiOS'

# ── XCFramework ──────────────────────────────────────────────────────────────

xcfw_ref = libs_group.new_file('Libs/DropLinkCore.xcframework')
xcfw_ref.source_tree = 'SOURCE_ROOT'
xcfw_ref.path = 'Libs/DropLinkCore.xcframework'
xcfw_ref.last_known_file_type = 'wrapper.xcframework'
xcfw_build_file = app_target.frameworks_build_phase.add_file_reference(xcfw_ref)
xcfw_build_file.settings = { 'ATTRIBUTES' => [] }  # Do Not Embed

# ── Sorgenti app ─────────────────────────────────────────────────────────────

{
  app_group   => 'App',
  core_group  => 'Core',
  disc_group  => 'Discovery',
  files_group => 'Files',
  vm_group    => 'ViewModels',
  util_group  => 'Utilities',
}.each do |grp, dir|
  add_dir(project, grp, app_target, dir)
end

# Views (ricorsivo)
add_dir(project, views_group, app_target, 'Views')

# ── Info.plist principale ─────────────────────────────────────────────────────

info_plist_path = File.join(IOS_DIR, 'Resources', 'Info.plist')
unless File.exist?(info_plist_path)
  File.write(info_plist_path, <<~XML)
    <?xml version="1.0" encoding="UTF-8"?>
    <!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
    <plist version="1.0">
    <dict>
        <key>CFBundleDevelopmentRegion</key>
        <string>$(DEVELOPMENT_LANGUAGE)</string>
        <key>CFBundleDisplayName</key>
        <string>DropLink</string>
        <key>CFBundleExecutable</key>
        <string>$(EXECUTABLE_NAME)</string>
        <key>CFBundleIdentifier</key>
        <string>$(PRODUCT_BUNDLE_IDENTIFIER)</string>
        <key>CFBundleInfoDictionaryVersion</key>
        <string>6.0</string>
        <key>CFBundleName</key>
        <string>$(PRODUCT_NAME)</string>
        <key>CFBundlePackageType</key>
        <string>$(PRODUCT_BUNDLE_PACKAGE_TYPE)</string>
        <key>CFBundleShortVersionString</key>
        <string>2.0.1</string>
        <key>CFBundleVersion</key>
        <string>1</string>
        <key>LSRequiresIPhoneOS</key>
        <true/>
        <key>NSLocalNetworkUsageDescription</key>
        <string>DropLink usa la rete locale per scoprire e connettersi ad altri dispositivi DropLink nelle vicinanze.</string>
        <key>NSBonjourServices</key>
        <array>
            <string>_droplink._tcp</string>
        </array>
        <key>UIFileSharingEnabled</key>
        <true/>
        <key>LSSupportsOpeningDocumentsInPlace</key>
        <true/>
        <key>UILaunchScreen</key>
        <dict/>
        <key>UIRequiredDeviceCapabilities</key>
        <array>
            <string>armv7</string>
        </array>
        <key>UISupportedInterfaceOrientations</key>
        <array>
            <string>UIInterfaceOrientationPortrait</string>
            <string>UIInterfaceOrientationLandscapeLeft</string>
            <string>UIInterfaceOrientationLandscapeRight</string>
        </array>
        <key>UISupportedInterfaceOrientations~ipad</key>
        <array>
            <string>UIInterfaceOrientationPortrait</string>
            <string>UIInterfaceOrientationPortraitUpsideDown</string>
            <string>UIInterfaceOrientationLandscapeLeft</string>
            <string>UIInterfaceOrientationLandscapeRight</string>
        </array>
    </dict>
    </plist>
  XML
end

info_ref = res_group.new_file('Resources/Info.plist')
info_ref.source_tree = 'SOURCE_ROOT'
info_ref.path = 'Resources/Info.plist'

ent_ref = res_group.new_file('Resources/DropLinkiOS.entitlements')
ent_ref.source_tree = 'SOURCE_ROOT'
ent_ref.path = 'Resources/DropLinkiOS.entitlements'

# ── Build settings — app ─────────────────────────────────────────────────────

LINKER_FLAGS = '-lc++ -lresolv -framework Security -framework SystemConfiguration -framework Network'
BRIDGING_HDR = '$(SRCROOT)/include/DropLinkCore.h'

app_target.build_configurations.each do |cfg|
  cfg.build_settings.merge!(
    'PRODUCT_BUNDLE_IDENTIFIER'      => BUNDLE_ID,
    'SWIFT_VERSION'                  => '5.9',
    'IPHONEOS_DEPLOYMENT_TARGET'     => '16.0',
    'TARGETED_DEVICE_FAMILY'         => '1,2',
    'INFOPLIST_FILE'                 => 'Resources/Info.plist',
    'CODE_SIGN_ENTITLEMENTS'         => 'Resources/DropLinkiOS.entitlements',
    'SWIFT_OBJC_BRIDGING_HEADER'     => BRIDGING_HDR,
    'OTHER_LDFLAGS'                  => LINKER_FLAGS,
    'LIBRARY_SEARCH_PATHS'           => '$(inherited)',
    'FRAMEWORK_SEARCH_PATHS'         => '$(inherited)',
    'DEVELOPMENT_TEAM'               => TEAM_ID,
    'CODE_SIGN_STYLE'                => 'Automatic',
    'ENABLE_BITCODE'                 => 'NO',
    'DEBUG_INFORMATION_FORMAT'       => cfg.name == 'Debug' ? 'dwarf' : 'dwarf-with-dsym',
    'SWIFT_OPTIMIZATION_LEVEL'       => cfg.name == 'Debug' ? '-Onone' : '-O',
    'SWIFT_ACTIVE_COMPILATION_CONDITIONS' => cfg.name == 'Debug' ? 'DEBUG' : '',
    'ASSETCATALOG_COMPILER_APPICON_NAME' => 'AppIcon',
    'CURRENT_PROJECT_VERSION'        => '1',
    'MARKETING_VERSION'              => '2.0.1',
  )
end

# ── Target: Share Extension ───────────────────────────────────────────────────

ext_target = project.new_target(:app_extension, 'DropLinkShareExtension', :ios, '16.0')
ext_target.product_name = 'DropLinkShareExtension'

# Sorgente extension
ext_swift_abs = File.join(IOS_DIR, 'ShareExtension', 'ShareViewController.swift')
add_swift_file(project, ext_group, ext_target, ext_swift_abs)

# Info.plist extension
ext_info_path = File.join(IOS_DIR, 'ShareExtension', 'Info.plist')
unless File.exist?(ext_info_path)
  File.write(ext_info_path, <<~XML)
    <?xml version="1.0" encoding="UTF-8"?>
    <!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
    <plist version="1.0">
    <dict>
        <key>CFBundleDevelopmentRegion</key>
        <string>$(DEVELOPMENT_LANGUAGE)</string>
        <key>CFBundleDisplayName</key>
        <string>DropLink</string>
        <key>CFBundleExecutable</key>
        <string>$(EXECUTABLE_NAME)</string>
        <key>CFBundleIdentifier</key>
        <string>$(PRODUCT_BUNDLE_IDENTIFIER)</string>
        <key>CFBundleInfoDictionaryVersion</key>
        <string>6.0</string>
        <key>CFBundleName</key>
        <string>$(PRODUCT_NAME)</string>
        <key>CFBundlePackageType</key>
        <string>$(PRODUCT_BUNDLE_PACKAGE_TYPE)</string>
        <key>CFBundleShortVersionString</key>
        <string>2.0.1</string>
        <key>CFBundleVersion</key>
        <string>1</string>
        <key>NSExtension</key>
        <dict>
            <key>NSExtensionAttributes</key>
            <dict>
                <key>NSExtensionActivationRule</key>
                <dict>
                    <key>NSExtensionActivationSupportsFileWithMaxCount</key>
                    <integer>10</integer>
                </dict>
            </dict>
            <key>NSExtensionPointIdentifier</key>
            <string>com.apple.share-services</string>
            <key>NSExtensionPrincipalClass</key>
            <string>$(PRODUCT_MODULE_NAME).ShareViewController</string>
        </dict>
    </dict>
    </plist>
  XML
end

ext_info_ref = ext_group.new_file('ShareExtension/Info.plist')
ext_info_ref.source_tree = 'SOURCE_ROOT'
ext_info_ref.path = 'ShareExtension/Info.plist'

ext_ent_ref = ext_group.new_file('ShareExtension/ShareExtension.entitlements')
ext_ent_ref.source_tree = 'SOURCE_ROOT'
ext_ent_ref.path = 'ShareExtension/ShareExtension.entitlements'

ext_target.build_configurations.each do |cfg|
  cfg.build_settings.merge!(
    'PRODUCT_BUNDLE_IDENTIFIER'  => EXT_BUNDLE,
    'SWIFT_VERSION'              => '5.9',
    'IPHONEOS_DEPLOYMENT_TARGET' => '16.0',
    'TARGETED_DEVICE_FAMILY'     => '1,2',
    'INFOPLIST_FILE'             => 'ShareExtension/Info.plist',
    'CODE_SIGN_ENTITLEMENTS'     => 'ShareExtension/ShareExtension.entitlements',
    'DEVELOPMENT_TEAM'           => TEAM_ID,
    'CODE_SIGN_STYLE'            => 'Automatic',
    'ENABLE_BITCODE'             => 'NO',
    'SWIFT_OPTIMIZATION_LEVEL'   => cfg.name == 'Debug' ? '-Onone' : '-O',
    'SWIFT_ACTIVE_COMPILATION_CONDITIONS' => cfg.name == 'Debug' ? 'DEBUG' : '',
    'CURRENT_PROJECT_VERSION'    => '1',
    'MARKETING_VERSION'          => '2.0.1',
  )
end

# Embed extension nell'app
embed_phase = app_target.new_copy_files_build_phase('Embed App Extensions')
embed_phase.symbol_dst_subfolder_spec = :plug_ins
ext_embed = embed_phase.add_file_reference(ext_target.product_reference)
ext_embed.settings = { 'ATTRIBUTES' => ['RemoveHeadersOnCopy'] }

# Dipendenza app → extension
app_target.add_dependency(ext_target)

# ── Target: Widget Extension (Live Activity) ──────────────────────────────────

widget_target = project.new_target(:app_extension, 'DropLinkTransferWidget', :ios, '16.2')
widget_target.product_name = 'DropLinkTransferWidget'

# Sorgenti widget — TransferLiveActivityWidget.swift e TransferWidgetBundle.swift
# LiveActivityAttributes.swift è condiviso con l'app principale (aggiunto separatamente)
widget_dir = File.join(IOS_DIR, 'TransferWidget')
Dir.glob(File.join(widget_dir, '*.swift')).sort.each do |f|
  add_swift_file(project, widget_group, widget_target, f)
end

# LiveActivityAttributes.swift è condiviso — aggiungilo al widget target (la reference esiste già)
live_attr_path = File.join(IOS_DIR, 'Utilities', 'LiveActivityAttributes.swift')
live_attr_ref  = util_group.files.find { |f| f.path&.include?('LiveActivityAttributes.swift') }
if live_attr_ref
  widget_target.source_build_phase.add_file_reference(live_attr_ref)
end

# Info.plist widget
widget_info_ref = widget_group.new_file('TransferWidget/Info.plist')
widget_info_ref.source_tree = 'SOURCE_ROOT'
widget_info_ref.path = 'TransferWidget/Info.plist'

widget_target.build_configurations.each do |cfg|
  cfg.build_settings.merge!(
    'PRODUCT_BUNDLE_IDENTIFIER'      => WIDGET_BUNDLE,
    'SWIFT_VERSION'                  => '5.9',
    'IPHONEOS_DEPLOYMENT_TARGET'     => '16.2',
    'TARGETED_DEVICE_FAMILY'         => '1,2',
    'INFOPLIST_FILE'                 => 'TransferWidget/Info.plist',
    'DEVELOPMENT_TEAM'               => TEAM_ID,
    'CODE_SIGN_STYLE'                => 'Automatic',
    'ENABLE_BITCODE'                 => 'NO',
    'SWIFT_OPTIMIZATION_LEVEL'       => cfg.name == 'Debug' ? '-Onone' : '-O',
    'SWIFT_ACTIVE_COMPILATION_CONDITIONS' => cfg.name == 'Debug' ? 'DEBUG' : '',
    'CURRENT_PROJECT_VERSION'        => '1',
    'MARKETING_VERSION'              => '2.0.1',
    # Widget Extension non usa il bridging header né la libreria Rust
  )
end

# Embed widget nell'app
widget_embed_phase = app_target.new_copy_files_build_phase('Embed Widget Extensions')
widget_embed_phase.symbol_dst_subfolder_spec = :plug_ins
widget_embed_file = widget_embed_phase.add_file_reference(widget_target.product_reference)
widget_embed_file.settings = { 'ATTRIBUTES' => ['RemoveHeadersOnCopy'] }

# Dipendenza app → widget
app_target.add_dependency(widget_target)

# ── Schema ───────────────────────────────────────────────────────────────────

scheme = Xcodeproj::XCScheme.new
scheme.add_build_target(app_target)
scheme.launch_action.buildable_product_runnable =
  Xcodeproj::XCScheme::BuildableProductRunnable.new(app_target)
scheme.save_as(PROJ_PATH, 'DropLinkiOS', true)

# ── Salva ────────────────────────────────────────────────────────────────────

project.save

puts "✅  Progetto generato: #{PROJ_PATH}"
puts ""
puts "Passi successivi in Xcode:"
puts "  1. Apri DropLinkiOS.xcodeproj"
puts "  2. Seleziona il team di firma (Signing & Capabilities)"
puts "  3. Verifica che DropLinkCore.xcframework sia in 'Frameworks, Libraries' con 'Do Not Embed'"
puts "  4. Build → Run su simulatore o device"
