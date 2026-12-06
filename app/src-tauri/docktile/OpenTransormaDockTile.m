// The Dock tile plug-in (#157): shows the app icon chosen in Settings → Appearance →
// App icon on a kept-in-Dock OpenTransorma while the app isn't running.
//
// macOS loads it from OpenTransorma.app/Contents/PlugIns/ (the app's Info.plist names it
// with `NSDockTilePlugIn`) into the Dock's own process and calls -setDockTile:. The
// running app (app_icon/dock_tile.rs) keeps the rendered icon, a 1024px PNG, in its own
// preferences domain (its bundle identifier) under `DockTileIcon`, and posts the
// distributed notification `<bundle identifier>.DockTileIconChanged` when it changes.
// No image means the default: the plug-in clears its view and the Dock shows the
// bundle's icon.
//
// Built by build.rs (universal, ad-hoc signed); keep the key and notification name in
// step with app_icon/dock_tile.rs (a test checks).

#import <AppKit/AppKit.h>

static NSString *const IconKey = @"DockTileIcon";
static NSString *const ChangedSuffix = @".DockTileIconChanged";

@interface OpenTransormaDockTilePlugIn : NSObject <NSDockTilePlugIn>
@property(nonatomic, strong) NSDockTile *tile;
@property(nonatomic, strong) id observer;
@property(nonatomic, copy) NSString *appID;
@end

@implementation OpenTransormaDockTilePlugIn

// The app's bundle identifier: the plug-in sits in <app>.app/Contents/PlugIns/.
- (NSString *)findAppID {
    NSURL *plugIn = [NSBundle bundleForClass:[self class]].bundleURL;
    NSURL *app = plugIn.URLByDeletingLastPathComponent  // PlugIns
                     .URLByDeletingLastPathComponent    // Contents
                     .URLByDeletingLastPathComponent;   // the .app
    return [NSBundle bundleWithURL:app].bundleIdentifier;
}

- (void)setDockTile:(NSDockTile *)dockTile {
    if (self.observer != nil) {
        [[NSDistributedNotificationCenter defaultCenter] removeObserver:self.observer];
        self.observer = nil;
    }
    if (dockTile == nil) {
        // The app's tile is going away (it was removed from the Dock): let go of it.
        self.tile.contentView = nil;
        self.tile = nil;
        return;
    }
    self.tile = dockTile;
    if (self.appID == nil) {
        self.appID = [self findAppID];
    }
    if (self.appID == nil) {
        return;
    }
    __weak OpenTransormaDockTilePlugIn *weakSelf = self;
    self.observer = [[NSDistributedNotificationCenter defaultCenter]
        addObserverForName:[self.appID stringByAppendingString:ChangedSuffix]
                    object:nil
                     queue:[NSOperationQueue mainQueue]
                usingBlock:^(__unused NSNotification *note) {
                  [weakSelf refresh];
                }];
    [self refresh];
}

// Reads the stored icon and shows it, or the bundle's icon when there is none.
- (void)refresh {
    NSDockTile *tile = self.tile;
    if (tile == nil || self.appID == nil) {
        return;
    }
    CFStringRef domain = (__bridge CFStringRef)self.appID;
    CFPreferencesAppSynchronize(domain);
    id value = CFBridgingRelease(CFPreferencesCopyAppValue((__bridge CFStringRef)IconKey, domain));
    NSImage *image = nil;
    if ([value isKindOfClass:[NSData class]]) {
        image = [[NSImage alloc] initWithData:value];
    }
    if (image == nil) {
        tile.contentView = nil;
    } else {
        NSImageView *view = [NSImageView imageViewWithImage:image];
        view.imageScaling = NSImageScaleProportionallyUpOrDown;
        view.frame = NSMakeRect(0, 0, tile.size.width, tile.size.height);
        tile.contentView = view;
    }
    [tile display];
}

- (void)dealloc {
    if (self.observer != nil) {
        [[NSDistributedNotificationCenter defaultCenter] removeObserver:self.observer];
    }
}

@end
