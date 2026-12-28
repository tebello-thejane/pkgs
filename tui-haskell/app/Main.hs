module Main (main) where

import Brick
import Brick.BChan
import Control.Concurrent (forkIO, threadDelay)
import Control.Monad (forM_, void, when)
import Control.Monad.IO.Class (liftIO)
import Control.Monad.State.Class (get, put)
import Data.Text qualified as T
import Data.Time (getCurrentTime)
import GHC.IO.Encoding (setLocaleEncoding, utf8)
import Graphics.Vty qualified as Vty
import System.Directory (getHomeDirectory)
import System.Environment (getArgs, lookupEnv)
import System.Exit
import System.IO

import Pkgs.App
import Pkgs.Process
import Pkgs.UI

data Cli = Cli { cBin :: Maybe FilePath, cClip :: Maybe String, cMouse :: Bool, cOpts :: Opts }

usage :: String
usage = unlines
  [ "usage: pkgs-tui-hs [--pkgs-bin PATH] [--clipboard clip|wl|x|osc52] [--no-cache]"
  , "                   [--source S[,S...]] [--view all|recent|diff|dups]"
  , "                   [--since 1h|24h|7d|30d] [--ascii] [--no-mouse] [QUERY]"
  , "       pkgs-tui-hs --version | --help" ]

parseArgs :: [String] -> Cli -> Either String Cli
parseArgs args c = case args of
  [] -> Right c
  "--pkgs-bin" : v : r -> parseArgs r c { cBin = Just v }
  "--clipboard" : v : r | v `elem` ["clip", "wl", "x", "osc52"] -> parseArgs r c { cClip = Just v }
  "--no-cache" : r -> opt r (\o -> o { oUseCache = False })
  "--no-mouse" : r -> parseArgs r c { cMouse = False }
  "--ascii" : r -> opt r (\o -> o { oAscii = True })
  "--source" : v : r -> opt r (\o -> o { oSources = Just (T.splitOn "," (T.pack v)) })
  "--view" : v : r | Just x <- lookup v views -> opt r (\o -> o { oView = x })
  "--since" : v : r | Just x <- lookup v windows -> opt r (\o -> o { oWindow = x })
  a@('-' : _) : _ -> Left ("bad option or value: " <> a)
  q : r | T.null (oFilter (cOpts c)) -> opt r (\o -> o { oFilter = T.pack q })
        | otherwise -> Left ("unexpected argument: " <> q)
  where
    opt r f = parseArgs r c { cOpts = f (cOpts c) }
    views = [("all", All), ("recent", Recent), ("diff", DiffView), ("dups", Dups)]
    windows = [("1h", H1), ("24h", H24), ("7d", D7), ("30d", D30)]

main :: IO ()
main = do
  setLocaleEncoding utf8
  args <- getArgs
  when (any (`elem` ["-h", "--help"]) args) $ putStr usage >> exitSuccess
  when ("--version" `elem` args) $ putStrLn "pkgs-tui-hs 0.1.0" >> exitSuccess
  Cli {..} <- either (\e -> die' 1 ("pkgs-tui-hs: " <> e <> "\n" <> usage)) pure
    (parseArgs args (Cli Nothing Nothing True defaultOpts))
  bin <- locate cBin >>= maybe (die' 4 "pkgs-tui-hs: pkgs not found; put it on PATH or pass --pkgs-bin PATH\n") pure
  tty <- (&&) <$> hIsTerminalDevice stdin <*> hIsTerminalDevice stdout
  when (not tty) $ die' 1 "pkgs-tui-hs: needs a terminal\n"
  home <- getHomeDirectory
  backend <- pickBackend cClip
  noColour <- maybe False (not . null) <$> lookupEnv "NO_COLOR"
  now <- getCurrentTime
  chan <- newBChan 64
  let send = writeBChan chan
      (st0, fx0) = startUp (initial cOpts { oHome = T.pack home, oClipboard = backendName backend } now)
      run = runEffect bin backend send
  -- The children start before the terminal is set up, so the cache read overlaps it.
  forM_ fx0 (background . runIO bin send)
  void $ customMain Nothing (Just chan) App
    { appDraw = draw
    , appChooseCursor = neverShowCursor
    , appHandleEvent = \ev -> handle ev >>= mapM_ run
    , appStartEvent = when cMouse enableMouseEvents
    , appAttrMap = const (theme (not noColour)) } st0
  where die' n msg = hPutStr stderr msg >> exitWith (ExitFailure n)

background :: IO () -> IO ()
background = void . forkIO

runIO :: FilePath -> (Msg -> IO ()) -> Effect -> IO ()
runIO bin send = \case
  FxCache n -> readCache bin >>= send . MCache n
  FxLive n -> streamLive bin n send
  FxDiff n o -> runDiff bin o >>= send . MDiff n
  FxSnapshot o -> runSnapshot bin o >>= send . MSnapshot
  FxExpireToast n -> threadDelay 3000000 >> send (MToastExpired n)
  _ -> pure ()

runEffect :: FilePath -> Backend -> (Msg -> IO ()) -> Effect -> EventM Name St ()
runEffect bin backend send = \case
  FxQuit -> halt
  FxCopy t | backend == Osc52 -> do
    vty <- getVtyHandle
    liftIO (Vty.outputByteBuffer (Vty.outputIface vty) (osc52 t))
    liftIO (background (send (MCopied t (Right ()))))
  FxCopy t -> liftIO (background (copyWith backend t >>= send . MCopied t))
  fx -> liftIO (background (runIO bin send fx))

handle :: BrickEvent Name Msg -> EventM Name St [Effect]
handle ev = do
  now <- liftIO getCurrentTime
  page <- maybe 10 (\e -> max 1 (snd (extentSize e) - 1)) <$> lookupExtent TableArea
  st <- (\s -> s { stNow = now, stPage = page }) <$> get
  let (st', fx) = case ev of
        AppEvent m -> onMsg m st
        VtyEvent (Vty.EvKey k ms) -> onKey k ms st
        MouseDown _ Vty.BScrollUp _ _ | free st -> (selectRow (stSel st - 3) st, [])
        MouseDown _ Vty.BScrollDown _ _ | free st -> (selectRow (stSel st + 3) st, [])
        MouseDown n Vty.BLeft _ _ | free st -> case n of
          RowAt i -> (selectRow i st { stFocus = OnTable }, [])
          SourceAt i -> (toggleNth i st { stSrcSel = i }, [])
          TabAt v -> setView v st
          FilterArea -> (st { stFocus = OnFilter }, [])
          TableArea -> (st, [])
        _ -> (st, [])
  put st'
  pure fx
  where free s = not (stHelp s || stPrompt s)
