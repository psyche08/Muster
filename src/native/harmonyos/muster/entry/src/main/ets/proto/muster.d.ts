import * as $protobuf from "@ohos/protobufjs";
import Long = require("long");
/** Namespace muster. */
export namespace muster {

    /** Namespace v1. */
    namespace v1 {

        /** Properties of an Envelope. */
        interface IEnvelope {

            /** Envelope id */
            id?: (number|Long|null);

            /** Envelope request */
            request?: (muster.v1.IRequest|null);

            /** Envelope response */
            response?: (muster.v1.IResponse|null);

            /** Envelope event */
            event?: (muster.v1.IEvent|null);

            /** Envelope cancel */
            cancel?: (muster.v1.ICancel|null);

            /** Envelope presence */
            presence?: (Uint8Array|null);

            /** Envelope target */
            target?: (string|null);

            /** Envelope presenceEnrollment */
            presenceEnrollment?: (Uint8Array|null);
        }

        /** Represents an Envelope. */
        class Envelope implements IEnvelope {

            /**
             * Constructs a new Envelope.
             * @param [properties] Properties to set
             */
            constructor(properties?: muster.v1.IEnvelope);

            /** Envelope id. */
            public id: (number|Long);

            /** Envelope request. */
            public request?: (muster.v1.IRequest|null);

            /** Envelope response. */
            public response?: (muster.v1.IResponse|null);

            /** Envelope event. */
            public event?: (muster.v1.IEvent|null);

            /** Envelope cancel. */
            public cancel?: (muster.v1.ICancel|null);

            /** Envelope presence. */
            public presence: Uint8Array;

            /** Envelope target. */
            public target: string;

            /** Envelope presenceEnrollment. */
            public presenceEnrollment: Uint8Array;

            /** Envelope msg. */
            public msg?: ("request"|"response"|"event"|"cancel");

            /**
             * Creates a new Envelope instance using the specified properties.
             * @param [properties] Properties to set
             * @returns Envelope instance
             */
            public static create(properties?: muster.v1.IEnvelope): muster.v1.Envelope;

            /**
             * Encodes the specified Envelope message. Does not implicitly {@link muster.v1.Envelope.verify|verify} messages.
             * @param message Envelope message or plain object to encode
             * @param [writer] Writer to encode to
             * @returns Writer
             */
            public static encode(message: muster.v1.IEnvelope, writer?: $protobuf.Writer): $protobuf.Writer;

            /**
             * Decodes an Envelope message from the specified reader or buffer.
             * @param reader Reader or buffer to decode from
             * @param [length] Message length if known beforehand
             * @returns Envelope
             * @throws {Error} If the payload is not a reader or valid buffer
             * @throws {$protobuf.util.ProtocolError} If required fields are missing
             */
            public static decode(reader: ($protobuf.Reader|Uint8Array), length?: number): muster.v1.Envelope;

            /**
             * Gets the default type url for Envelope
             * @param [typeUrlPrefix] your custom typeUrlPrefix(default "type.googleapis.com")
             * @returns The default type url
             */
            public static getTypeUrl(typeUrlPrefix?: string): string;
        }

        /** Properties of a Cancel. */
        interface ICancel {
        }

        /** Represents a Cancel. */
        class Cancel implements ICancel {

            /**
             * Constructs a new Cancel.
             * @param [properties] Properties to set
             */
            constructor(properties?: muster.v1.ICancel);

            /**
             * Creates a new Cancel instance using the specified properties.
             * @param [properties] Properties to set
             * @returns Cancel instance
             */
            public static create(properties?: muster.v1.ICancel): muster.v1.Cancel;

            /**
             * Encodes the specified Cancel message. Does not implicitly {@link muster.v1.Cancel.verify|verify} messages.
             * @param message Cancel message or plain object to encode
             * @param [writer] Writer to encode to
             * @returns Writer
             */
            public static encode(message: muster.v1.ICancel, writer?: $protobuf.Writer): $protobuf.Writer;

            /**
             * Decodes a Cancel message from the specified reader or buffer.
             * @param reader Reader or buffer to decode from
             * @param [length] Message length if known beforehand
             * @returns Cancel
             * @throws {Error} If the payload is not a reader or valid buffer
             * @throws {$protobuf.util.ProtocolError} If required fields are missing
             */
            public static decode(reader: ($protobuf.Reader|Uint8Array), length?: number): muster.v1.Cancel;

            /**
             * Gets the default type url for Cancel
             * @param [typeUrlPrefix] your custom typeUrlPrefix(default "type.googleapis.com")
             * @returns The default type url
             */
            public static getTypeUrl(typeUrlPrefix?: string): string;
        }

        /** Properties of an Error. */
        interface IError {

            /** Error code */
            code?: (muster.v1.Error.Code|null);

            /** Error message */
            message?: (string|null);
        }

        /** Represents an Error. */
        class Error implements IError {

            /**
             * Constructs a new Error.
             * @param [properties] Properties to set
             */
            constructor(properties?: muster.v1.IError);

            /** Error code. */
            public code: muster.v1.Error.Code;

            /** Error message. */
            public message: string;

            /**
             * Creates a new Error instance using the specified properties.
             * @param [properties] Properties to set
             * @returns Error instance
             */
            public static create(properties?: muster.v1.IError): muster.v1.Error;

            /**
             * Encodes the specified Error message. Does not implicitly {@link muster.v1.Error.verify|verify} messages.
             * @param message Error message or plain object to encode
             * @param [writer] Writer to encode to
             * @returns Writer
             */
            public static encode(message: muster.v1.IError, writer?: $protobuf.Writer): $protobuf.Writer;

            /**
             * Decodes an Error message from the specified reader or buffer.
             * @param reader Reader or buffer to decode from
             * @param [length] Message length if known beforehand
             * @returns Error
             * @throws {Error} If the payload is not a reader or valid buffer
             * @throws {$protobuf.util.ProtocolError} If required fields are missing
             */
            public static decode(reader: ($protobuf.Reader|Uint8Array), length?: number): muster.v1.Error;

            /**
             * Gets the default type url for Error
             * @param [typeUrlPrefix] your custom typeUrlPrefix(default "type.googleapis.com")
             * @returns The default type url
             */
            public static getTypeUrl(typeUrlPrefix?: string): string;
        }

        namespace Error {

            /** Code enum. */
            enum Code {
                UNKNOWN = 0,
                UNAUTHORIZED = 1,
                NOT_FOUND = 2,
                INVALID = 3,
                UNAVAILABLE = 4,
                CONFLICT = 5,
                TIMEOUT = 6,
                LOCKED_USE_REQUIRED = 7,
                BUSY = 8
            }
        }

        /** Properties of an Ack. */
        interface IAck {
        }

        /** Represents an Ack. */
        class Ack implements IAck {

            /**
             * Constructs a new Ack.
             * @param [properties] Properties to set
             */
            constructor(properties?: muster.v1.IAck);

            /**
             * Creates a new Ack instance using the specified properties.
             * @param [properties] Properties to set
             * @returns Ack instance
             */
            public static create(properties?: muster.v1.IAck): muster.v1.Ack;

            /**
             * Encodes the specified Ack message. Does not implicitly {@link muster.v1.Ack.verify|verify} messages.
             * @param message Ack message or plain object to encode
             * @param [writer] Writer to encode to
             * @returns Writer
             */
            public static encode(message: muster.v1.IAck, writer?: $protobuf.Writer): $protobuf.Writer;

            /**
             * Decodes an Ack message from the specified reader or buffer.
             * @param reader Reader or buffer to decode from
             * @param [length] Message length if known beforehand
             * @returns Ack
             * @throws {Error} If the payload is not a reader or valid buffer
             * @throws {$protobuf.util.ProtocolError} If required fields are missing
             */
            public static decode(reader: ($protobuf.Reader|Uint8Array), length?: number): muster.v1.Ack;

            /**
             * Gets the default type url for Ack
             * @param [typeUrlPrefix] your custom typeUrlPrefix(default "type.googleapis.com")
             * @returns The default type url
             */
            public static getTypeUrl(typeUrlPrefix?: string): string;
        }

        /** Properties of an OpResult. */
        interface IOpResult {

            /** OpResult status */
            status?: (muster.v1.OpResult.Status|null);

            /** OpResult message */
            message?: (string|null);

            /** OpResult resultId */
            resultId?: (string|null);

            /** OpResult unconfirmed */
            unconfirmed?: (string|null);
        }

        /** Represents an OpResult. */
        class OpResult implements IOpResult {

            /**
             * Constructs a new OpResult.
             * @param [properties] Properties to set
             */
            constructor(properties?: muster.v1.IOpResult);

            /** OpResult status. */
            public status: muster.v1.OpResult.Status;

            /** OpResult message. */
            public message: string;

            /** OpResult resultId. */
            public resultId: string;

            /** OpResult unconfirmed. */
            public unconfirmed: string;

            /**
             * Creates a new OpResult instance using the specified properties.
             * @param [properties] Properties to set
             * @returns OpResult instance
             */
            public static create(properties?: muster.v1.IOpResult): muster.v1.OpResult;

            /**
             * Encodes the specified OpResult message. Does not implicitly {@link muster.v1.OpResult.verify|verify} messages.
             * @param message OpResult message or plain object to encode
             * @param [writer] Writer to encode to
             * @returns Writer
             */
            public static encode(message: muster.v1.IOpResult, writer?: $protobuf.Writer): $protobuf.Writer;

            /**
             * Decodes an OpResult message from the specified reader or buffer.
             * @param reader Reader or buffer to decode from
             * @param [length] Message length if known beforehand
             * @returns OpResult
             * @throws {Error} If the payload is not a reader or valid buffer
             * @throws {$protobuf.util.ProtocolError} If required fields are missing
             */
            public static decode(reader: ($protobuf.Reader|Uint8Array), length?: number): muster.v1.OpResult;

            /**
             * Gets the default type url for OpResult
             * @param [typeUrlPrefix] your custom typeUrlPrefix(default "type.googleapis.com")
             * @returns The default type url
             */
            public static getTypeUrl(typeUrlPrefix?: string): string;
        }

        namespace OpResult {

            /** Status enum. */
            enum Status {
                APPLIED = 0,
                DUPLICATE = 1,
                REJECTED = 2,
                UNKNOWN = 3,
                USER_CONFIRMED = 4
            }
        }

        /** Properties of a Request. */
        interface IRequest {

            /** Request deviceInfo */
            deviceInfo?: (muster.v1.IDeviceInfoRequest|null);

            /** Request deviceWatch */
            deviceWatch?: (muster.v1.IDeviceWatchRequest|null);

            /** Request deviceSetRelay */
            deviceSetRelay?: (muster.v1.IDeviceSetRelayRequest|null);

            /** Request deviceRequestAccessibility */
            deviceRequestAccessibility?: (muster.v1.IDeviceRequestAccessibilityRequest|null);

            /** Request deviceDebug */
            deviceDebug?: (muster.v1.IDeviceDebugRequest|null);

            /** Request deviceSetCover */
            deviceSetCover?: (muster.v1.IDeviceSetCoverRequest|null);

            /** Request lockedUsePrepare */
            lockedUsePrepare?: (muster.v1.ILockedUsePrepareRequest|null);

            /** Request lockedUseExecute */
            lockedUseExecute?: (muster.v1.ILockedUseExecuteRequest|null);

            /** Request lockedUseCancel */
            lockedUseCancel?: (muster.v1.ILockedUseCancelRequest|null);

            /** Request deviceRequestAutomation */
            deviceRequestAutomation?: (muster.v1.IDeviceRequestAutomationRequest|null);

            /** Request networkStatus */
            networkStatus?: (muster.v1.INetworkStatusRequest|null);

            /** Request networkCreate */
            networkCreate?: (muster.v1.INetworkCreateRequest|null);

            /** Request networkInvite */
            networkInvite?: (muster.v1.INetworkInviteRequest|null);

            /** Request networkJoin */
            networkJoin?: (muster.v1.INetworkJoinRequest|null);

            /** Request networkPending */
            networkPending?: (muster.v1.INetworkPendingRequest|null);

            /** Request networkDecide */
            networkDecide?: (muster.v1.INetworkDecideRequest|null);

            /** Request networkRemove */
            networkRemove?: (muster.v1.INetworkRemoveRequest|null);

            /** Request networkSetScopes */
            networkSetScopes?: (muster.v1.INetworkSetScopesRequest|null);

            /** Request policyGet */
            policyGet?: (muster.v1.IPolicyGetRequest|null);

            /** Request policySet */
            policySet?: (muster.v1.IPolicySetRequest|null);

            /** Request terminalSessions */
            terminalSessions?: (muster.v1.ITerminalSessionsRequest|null);

            /** Request terminalAttach */
            terminalAttach?: (muster.v1.ITerminalAttachRequest|null);

            /** Request terminalInput */
            terminalInput?: (muster.v1.ITerminalInputRequest|null);

            /** Request terminalCreate */
            terminalCreate?: (muster.v1.ITerminalCreateRequest|null);

            /** Request terminalResize */
            terminalResize?: (muster.v1.ITerminalResizeRequest|null);

            /** Request terminalClose */
            terminalClose?: (muster.v1.ITerminalCloseRequest|null);

            /** Request terminalHistory */
            terminalHistory?: (muster.v1.ITerminalHistoryRequest|null);

            /** Request agentTerminal */
            agentTerminal?: (muster.v1.IAgentTerminalRequest|null);

            /** Request terminalRun */
            terminalRun?: (muster.v1.ITerminalRunRequest|null);

            /** Request terminalRuns */
            terminalRuns?: (muster.v1.ITerminalRunsRequest|null);

            /** Request agentList */
            agentList?: (muster.v1.IAgentListRequest|null);

            /** Request agentWatch */
            agentWatch?: (muster.v1.IAgentWatchRequest|null);

            /** Request agentMessages */
            agentMessages?: (muster.v1.IAgentMessagesRequest|null);

            /** Request agentSend */
            agentSend?: (muster.v1.IAgentSendRequest|null);

            /** Request agentRespond */
            agentRespond?: (muster.v1.IAgentRespondRequest|null);

            /** Request agentInterrupt */
            agentInterrupt?: (muster.v1.IAgentInterruptRequest|null);

            /** Request agentFiles */
            agentFiles?: (muster.v1.IAgentFilesRequest|null);

            /** Request agentFile */
            agentFile?: (muster.v1.IAgentFileRequest|null);

            /** Request agentGit */
            agentGit?: (muster.v1.IAgentGitRequest|null);

            /** Request browserCall */
            browserCall?: (muster.v1.IBrowserCallRequest|null);

            /** Request browserSetup */
            browserSetup?: (muster.v1.IBrowserSetupRequest|null);

            /** Request agentChats */
            agentChats?: (muster.v1.IAgentChatsRequest|null);

            /** Request agentChatOpen */
            agentChatOpen?: (muster.v1.IAgentChatOpenRequest|null);

            /** Request agentChatOptions */
            agentChatOptions?: (muster.v1.IAgentChatOptionsRequest|null);

            /** Request agentChatSetOptions */
            agentChatSetOptions?: (muster.v1.IAgentChatSetOptionsRequest|null);

            /** Request networkReaddress */
            networkReaddress?: (muster.v1.INetworkReaddressRequest|null);

            /** Request networkRename */
            networkRename?: (muster.v1.INetworkRenameRequest|null);

            /** Request desktopUpdateLease */
            desktopUpdateLease?: (muster.v1.IDesktopUpdateLeaseRequest|null);

            /** Request agentInspect */
            agentInspect?: (muster.v1.IAgentInspectRequest|null);

            /** Request diagnosticsUpload */
            diagnosticsUpload?: (muster.v1.IDiagnosticsUploadRequest|null);

            /** Request lockedUseRenew */
            lockedUseRenew?: (muster.v1.ILockedUseRenewRequest|null);

            /** Request lockedUseExtend */
            lockedUseExtend?: (muster.v1.ILockedUseExtendRequest|null);

            /** Request networkRefresh */
            networkRefresh?: (muster.v1.INetworkRefreshRequest|null);

            /** Request orcaCreate */
            orcaCreate?: (muster.v1.IOrcaCreateRequest|null);

            /** Request agentSideQuestion */
            agentSideQuestion?: (muster.v1.IAgentSideQuestionRequest|null);

            /** Request agentComplete */
            agentComplete?: (muster.v1.IAgentCompleteRequest|null);

            /** Request devicePresence */
            devicePresence?: (muster.v1.IDevicePresenceRequest|null);

            /** Request networkPresence */
            networkPresence?: (muster.v1.INetworkPresenceRequest|null);

            /** Request deviceInstallPresence */
            deviceInstallPresence?: (muster.v1.IDeviceInstallPresenceRequest|null);

            /** Request agentSendStatus */
            agentSendStatus?: (muster.v1.IAgentSendRequest|null);

            /** Request forwardOpen */
            forwardOpen?: (muster.v1.IForwardOpenRequest|null);

            /** Request multica */
            multica?: (muster.v1.IMulticaRequest|null);

            /** Request multicaBrowse */
            multicaBrowse?: (muster.v1.IMulticaBrowseRequest|null);

            /** Request agentNativeCreate */
            agentNativeCreate?: (muster.v1.IAgentNativeCreateRequest|null);

            /** Request agentConfirmDelivered */
            agentConfirmDelivered?: (muster.v1.IAgentSendRequest|null);

            /** Request vision */
            vision?: (muster.v1.IVisionRequest|null);

            /** Request agentOrganize */
            agentOrganize?: (muster.v1.IAgentOrganizeRequest|null);

            /** Request agentScheduler */
            agentScheduler?: (muster.v1.IAgentSchedulerRequest|null);

            /** Request deviceRequestScreenRecording */
            deviceRequestScreenRecording?: (muster.v1.IDeviceRequestScreenRecordingRequest|null);

            /** Request multicaService */
            multicaService?: (muster.v1.IMulticaServiceRequest|null);

            /** Request multicaMutation */
            multicaMutation?: (muster.v1.IMulticaMutation|null);

            /** Request deviceSetBlackout */
            deviceSetBlackout?: (muster.v1.IDeviceSetCoverRequest|null);

            /** Request agentDispatch */
            agentDispatch?: (muster.v1.IAgentDispatchRequest|null);

            /** Request desktopSession */
            desktopSession?: (muster.v1.IDesktopSessionRequest|null);

            /** Request networkRetryVnet */
            networkRetryVnet?: (muster.v1.INetworkRetryVnetRequest|null);

            /** Request networkSetAccessMode */
            networkSetAccessMode?: (muster.v1.INetworkSetAccessModeRequest|null);

            /** Request voiceInput */
            voiceInput?: (muster.v1.IVoiceInputRequest|null);

            /** Request transcribe */
            transcribe?: (muster.v1.ITranscribeRequest|null);
        }

        /** Represents a Request. */
        class Request implements IRequest {

            /**
             * Constructs a new Request.
             * @param [properties] Properties to set
             */
            constructor(properties?: muster.v1.IRequest);

            /** Request deviceInfo. */
            public deviceInfo?: (muster.v1.IDeviceInfoRequest|null);

            /** Request deviceWatch. */
            public deviceWatch?: (muster.v1.IDeviceWatchRequest|null);

            /** Request deviceSetRelay. */
            public deviceSetRelay?: (muster.v1.IDeviceSetRelayRequest|null);

            /** Request deviceRequestAccessibility. */
            public deviceRequestAccessibility?: (muster.v1.IDeviceRequestAccessibilityRequest|null);

            /** Request deviceDebug. */
            public deviceDebug?: (muster.v1.IDeviceDebugRequest|null);

            /** Request deviceSetCover. */
            public deviceSetCover?: (muster.v1.IDeviceSetCoverRequest|null);

            /** Request lockedUsePrepare. */
            public lockedUsePrepare?: (muster.v1.ILockedUsePrepareRequest|null);

            /** Request lockedUseExecute. */
            public lockedUseExecute?: (muster.v1.ILockedUseExecuteRequest|null);

            /** Request lockedUseCancel. */
            public lockedUseCancel?: (muster.v1.ILockedUseCancelRequest|null);

            /** Request deviceRequestAutomation. */
            public deviceRequestAutomation?: (muster.v1.IDeviceRequestAutomationRequest|null);

            /** Request networkStatus. */
            public networkStatus?: (muster.v1.INetworkStatusRequest|null);

            /** Request networkCreate. */
            public networkCreate?: (muster.v1.INetworkCreateRequest|null);

            /** Request networkInvite. */
            public networkInvite?: (muster.v1.INetworkInviteRequest|null);

            /** Request networkJoin. */
            public networkJoin?: (muster.v1.INetworkJoinRequest|null);

            /** Request networkPending. */
            public networkPending?: (muster.v1.INetworkPendingRequest|null);

            /** Request networkDecide. */
            public networkDecide?: (muster.v1.INetworkDecideRequest|null);

            /** Request networkRemove. */
            public networkRemove?: (muster.v1.INetworkRemoveRequest|null);

            /** Request networkSetScopes. */
            public networkSetScopes?: (muster.v1.INetworkSetScopesRequest|null);

            /** Request policyGet. */
            public policyGet?: (muster.v1.IPolicyGetRequest|null);

            /** Request policySet. */
            public policySet?: (muster.v1.IPolicySetRequest|null);

            /** Request terminalSessions. */
            public terminalSessions?: (muster.v1.ITerminalSessionsRequest|null);

            /** Request terminalAttach. */
            public terminalAttach?: (muster.v1.ITerminalAttachRequest|null);

            /** Request terminalInput. */
            public terminalInput?: (muster.v1.ITerminalInputRequest|null);

            /** Request terminalCreate. */
            public terminalCreate?: (muster.v1.ITerminalCreateRequest|null);

            /** Request terminalResize. */
            public terminalResize?: (muster.v1.ITerminalResizeRequest|null);

            /** Request terminalClose. */
            public terminalClose?: (muster.v1.ITerminalCloseRequest|null);

            /** Request terminalHistory. */
            public terminalHistory?: (muster.v1.ITerminalHistoryRequest|null);

            /** Request agentTerminal. */
            public agentTerminal?: (muster.v1.IAgentTerminalRequest|null);

            /** Request terminalRun. */
            public terminalRun?: (muster.v1.ITerminalRunRequest|null);

            /** Request terminalRuns. */
            public terminalRuns?: (muster.v1.ITerminalRunsRequest|null);

            /** Request agentList. */
            public agentList?: (muster.v1.IAgentListRequest|null);

            /** Request agentWatch. */
            public agentWatch?: (muster.v1.IAgentWatchRequest|null);

            /** Request agentMessages. */
            public agentMessages?: (muster.v1.IAgentMessagesRequest|null);

            /** Request agentSend. */
            public agentSend?: (muster.v1.IAgentSendRequest|null);

            /** Request agentRespond. */
            public agentRespond?: (muster.v1.IAgentRespondRequest|null);

            /** Request agentInterrupt. */
            public agentInterrupt?: (muster.v1.IAgentInterruptRequest|null);

            /** Request agentFiles. */
            public agentFiles?: (muster.v1.IAgentFilesRequest|null);

            /** Request agentFile. */
            public agentFile?: (muster.v1.IAgentFileRequest|null);

            /** Request agentGit. */
            public agentGit?: (muster.v1.IAgentGitRequest|null);

            /** Request browserCall. */
            public browserCall?: (muster.v1.IBrowserCallRequest|null);

            /** Request browserSetup. */
            public browserSetup?: (muster.v1.IBrowserSetupRequest|null);

            /** Request agentChats. */
            public agentChats?: (muster.v1.IAgentChatsRequest|null);

            /** Request agentChatOpen. */
            public agentChatOpen?: (muster.v1.IAgentChatOpenRequest|null);

            /** Request agentChatOptions. */
            public agentChatOptions?: (muster.v1.IAgentChatOptionsRequest|null);

            /** Request agentChatSetOptions. */
            public agentChatSetOptions?: (muster.v1.IAgentChatSetOptionsRequest|null);

            /** Request networkReaddress. */
            public networkReaddress?: (muster.v1.INetworkReaddressRequest|null);

            /** Request networkRename. */
            public networkRename?: (muster.v1.INetworkRenameRequest|null);

            /** Request desktopUpdateLease. */
            public desktopUpdateLease?: (muster.v1.IDesktopUpdateLeaseRequest|null);

            /** Request agentInspect. */
            public agentInspect?: (muster.v1.IAgentInspectRequest|null);

            /** Request diagnosticsUpload. */
            public diagnosticsUpload?: (muster.v1.IDiagnosticsUploadRequest|null);

            /** Request lockedUseRenew. */
            public lockedUseRenew?: (muster.v1.ILockedUseRenewRequest|null);

            /** Request lockedUseExtend. */
            public lockedUseExtend?: (muster.v1.ILockedUseExtendRequest|null);

            /** Request networkRefresh. */
            public networkRefresh?: (muster.v1.INetworkRefreshRequest|null);

            /** Request orcaCreate. */
            public orcaCreate?: (muster.v1.IOrcaCreateRequest|null);

            /** Request agentSideQuestion. */
            public agentSideQuestion?: (muster.v1.IAgentSideQuestionRequest|null);

            /** Request agentComplete. */
            public agentComplete?: (muster.v1.IAgentCompleteRequest|null);

            /** Request devicePresence. */
            public devicePresence?: (muster.v1.IDevicePresenceRequest|null);

            /** Request networkPresence. */
            public networkPresence?: (muster.v1.INetworkPresenceRequest|null);

            /** Request deviceInstallPresence. */
            public deviceInstallPresence?: (muster.v1.IDeviceInstallPresenceRequest|null);

            /** Request agentSendStatus. */
            public agentSendStatus?: (muster.v1.IAgentSendRequest|null);

            /** Request forwardOpen. */
            public forwardOpen?: (muster.v1.IForwardOpenRequest|null);

            /** Request multica. */
            public multica?: (muster.v1.IMulticaRequest|null);

            /** Request multicaBrowse. */
            public multicaBrowse?: (muster.v1.IMulticaBrowseRequest|null);

            /** Request agentNativeCreate. */
            public agentNativeCreate?: (muster.v1.IAgentNativeCreateRequest|null);

            /** Request agentConfirmDelivered. */
            public agentConfirmDelivered?: (muster.v1.IAgentSendRequest|null);

            /** Request vision. */
            public vision?: (muster.v1.IVisionRequest|null);

            /** Request agentOrganize. */
            public agentOrganize?: (muster.v1.IAgentOrganizeRequest|null);

            /** Request agentScheduler. */
            public agentScheduler?: (muster.v1.IAgentSchedulerRequest|null);

            /** Request deviceRequestScreenRecording. */
            public deviceRequestScreenRecording?: (muster.v1.IDeviceRequestScreenRecordingRequest|null);

            /** Request multicaService. */
            public multicaService?: (muster.v1.IMulticaServiceRequest|null);

            /** Request multicaMutation. */
            public multicaMutation?: (muster.v1.IMulticaMutation|null);

            /** Request deviceSetBlackout. */
            public deviceSetBlackout?: (muster.v1.IDeviceSetCoverRequest|null);

            /** Request agentDispatch. */
            public agentDispatch?: (muster.v1.IAgentDispatchRequest|null);

            /** Request desktopSession. */
            public desktopSession?: (muster.v1.IDesktopSessionRequest|null);

            /** Request networkRetryVnet. */
            public networkRetryVnet?: (muster.v1.INetworkRetryVnetRequest|null);

            /** Request networkSetAccessMode. */
            public networkSetAccessMode?: (muster.v1.INetworkSetAccessModeRequest|null);

            /** Request voiceInput. */
            public voiceInput?: (muster.v1.IVoiceInputRequest|null);

            /** Request transcribe. */
            public transcribe?: (muster.v1.ITranscribeRequest|null);

            /** Request req. */
            public req?: ("deviceInfo"|"deviceWatch"|"deviceSetRelay"|"deviceRequestAccessibility"|"deviceDebug"|"deviceSetCover"|"lockedUsePrepare"|"lockedUseExecute"|"lockedUseCancel"|"deviceRequestAutomation"|"networkStatus"|"networkCreate"|"networkInvite"|"networkJoin"|"networkPending"|"networkDecide"|"networkRemove"|"networkSetScopes"|"policyGet"|"policySet"|"terminalSessions"|"terminalAttach"|"terminalInput"|"terminalCreate"|"terminalResize"|"terminalClose"|"terminalHistory"|"agentTerminal"|"terminalRun"|"terminalRuns"|"agentList"|"agentWatch"|"agentMessages"|"agentSend"|"agentRespond"|"agentInterrupt"|"agentFiles"|"agentFile"|"agentGit"|"browserCall"|"browserSetup"|"agentChats"|"agentChatOpen"|"agentChatOptions"|"agentChatSetOptions"|"networkReaddress"|"networkRename"|"desktopUpdateLease"|"agentInspect"|"diagnosticsUpload"|"lockedUseRenew"|"lockedUseExtend"|"networkRefresh"|"orcaCreate"|"agentSideQuestion"|"agentComplete"|"devicePresence"|"networkPresence"|"deviceInstallPresence"|"agentSendStatus"|"forwardOpen"|"multica"|"multicaBrowse"|"agentNativeCreate"|"agentConfirmDelivered"|"vision"|"agentOrganize"|"agentScheduler"|"deviceRequestScreenRecording"|"multicaService"|"multicaMutation"|"deviceSetBlackout"|"agentDispatch"|"desktopSession"|"networkRetryVnet"|"networkSetAccessMode"|"voiceInput"|"transcribe");

            /**
             * Creates a new Request instance using the specified properties.
             * @param [properties] Properties to set
             * @returns Request instance
             */
            public static create(properties?: muster.v1.IRequest): muster.v1.Request;

            /**
             * Encodes the specified Request message. Does not implicitly {@link muster.v1.Request.verify|verify} messages.
             * @param message Request message or plain object to encode
             * @param [writer] Writer to encode to
             * @returns Writer
             */
            public static encode(message: muster.v1.IRequest, writer?: $protobuf.Writer): $protobuf.Writer;

            /**
             * Decodes a Request message from the specified reader or buffer.
             * @param reader Reader or buffer to decode from
             * @param [length] Message length if known beforehand
             * @returns Request
             * @throws {Error} If the payload is not a reader or valid buffer
             * @throws {$protobuf.util.ProtocolError} If required fields are missing
             */
            public static decode(reader: ($protobuf.Reader|Uint8Array), length?: number): muster.v1.Request;

            /**
             * Gets the default type url for Request
             * @param [typeUrlPrefix] your custom typeUrlPrefix(default "type.googleapis.com")
             * @returns The default type url
             */
            public static getTypeUrl(typeUrlPrefix?: string): string;
        }

        /** Properties of an OrcaCreateRequest. */
        interface IOrcaCreateRequest {

            /** OrcaCreateRequest opId */
            opId?: (string|null);

            /** OrcaCreateRequest directory */
            directory?: (string|null);

            /** OrcaCreateRequest agent */
            agent?: (string|null);

            /** OrcaCreateRequest env */
            env?: ({ [k: string]: string }|null);

            /** OrcaCreateRequest permissionMode */
            permissionMode?: (string|null);

            /** OrcaCreateRequest worktree */
            worktree?: (string|null);

            /** OrcaCreateRequest trust */
            trust?: (boolean|null);

            /** OrcaCreateRequest catbossModel */
            catbossModel?: (string|null);
        }

        /** Represents an OrcaCreateRequest. */
        class OrcaCreateRequest implements IOrcaCreateRequest {

            /**
             * Constructs a new OrcaCreateRequest.
             * @param [properties] Properties to set
             */
            constructor(properties?: muster.v1.IOrcaCreateRequest);

            /** OrcaCreateRequest opId. */
            public opId: string;

            /** OrcaCreateRequest directory. */
            public directory: string;

            /** OrcaCreateRequest agent. */
            public agent: string;

            /** OrcaCreateRequest env. */
            public env: { [k: string]: string };

            /** OrcaCreateRequest permissionMode. */
            public permissionMode: string;

            /** OrcaCreateRequest worktree. */
            public worktree: string;

            /** OrcaCreateRequest trust. */
            public trust: boolean;

            /** OrcaCreateRequest catbossModel. */
            public catbossModel: string;

            /**
             * Creates a new OrcaCreateRequest instance using the specified properties.
             * @param [properties] Properties to set
             * @returns OrcaCreateRequest instance
             */
            public static create(properties?: muster.v1.IOrcaCreateRequest): muster.v1.OrcaCreateRequest;

            /**
             * Encodes the specified OrcaCreateRequest message. Does not implicitly {@link muster.v1.OrcaCreateRequest.verify|verify} messages.
             * @param message OrcaCreateRequest message or plain object to encode
             * @param [writer] Writer to encode to
             * @returns Writer
             */
            public static encode(message: muster.v1.IOrcaCreateRequest, writer?: $protobuf.Writer): $protobuf.Writer;

            /**
             * Decodes an OrcaCreateRequest message from the specified reader or buffer.
             * @param reader Reader or buffer to decode from
             * @param [length] Message length if known beforehand
             * @returns OrcaCreateRequest
             * @throws {Error} If the payload is not a reader or valid buffer
             * @throws {$protobuf.util.ProtocolError} If required fields are missing
             */
            public static decode(reader: ($protobuf.Reader|Uint8Array), length?: number): muster.v1.OrcaCreateRequest;

            /**
             * Gets the default type url for OrcaCreateRequest
             * @param [typeUrlPrefix] your custom typeUrlPrefix(default "type.googleapis.com")
             * @returns The default type url
             */
            public static getTypeUrl(typeUrlPrefix?: string): string;
        }

        /** Properties of a Response. */
        interface IResponse {

            /** Response error */
            error?: (muster.v1.IError|null);

            /** Response ack */
            ack?: (muster.v1.IAck|null);

            /** Response opResult */
            opResult?: (muster.v1.IOpResult|null);

            /** Response deviceInfo */
            deviceInfo?: (muster.v1.IDeviceInfo|null);

            /** Response debugText */
            debugText?: (muster.v1.IDebugText|null);

            /** Response lockedUseChallenge */
            lockedUseChallenge?: (muster.v1.ILockedUseChallenge|null);

            /** Response networkStatus */
            networkStatus?: (muster.v1.INetworkStatus|null);

            /** Response inviteText */
            inviteText?: (muster.v1.IInviteText|null);

            /** Response pendingJoins */
            pendingJoins?: (muster.v1.IPendingJoins|null);

            /** Response policy */
            policy?: (muster.v1.IPolicy|null);

            /** Response terminalSessions */
            terminalSessions?: (muster.v1.ITerminalSessionList|null);

            /** Response terminalSession */
            terminalSession?: (muster.v1.ITerminalSession|null);

            /** Response terminalLines */
            terminalLines?: (muster.v1.ITerminalLines|null);

            /** Response terminalRuns */
            terminalRuns?: (muster.v1.ITerminalRunList|null);

            /** Response agentSessions */
            agentSessions?: (muster.v1.IAgentSessionPage|null);

            /** Response agentMessages */
            agentMessages?: (muster.v1.IAgentMessagePage|null);

            /** Response agentSession */
            agentSession?: (muster.v1.IAgentSession|null);

            /** Response fileList */
            fileList?: (muster.v1.IFileList|null);

            /** Response fileContent */
            fileContent?: (muster.v1.IFileContent|null);

            /** Response gitLog */
            gitLog?: (muster.v1.IGitLog|null);

            /** Response browserStatus */
            browserStatus?: (muster.v1.IBrowserStatus|null);

            /** Response agentChats */
            agentChats?: (muster.v1.IAgentChatCatalog|null);

            /** Response agentChatOptions */
            agentChatOptions?: (muster.v1.IAgentChatOptions|null);

            /** Response diagnosticsSaved */
            diagnosticsSaved?: (muster.v1.IDiagnosticsSaved|null);

            /** Response agentSideAnswer */
            agentSideAnswer?: (muster.v1.IAgentSideAnswer|null);

            /** Response agentCompletion */
            agentCompletion?: (muster.v1.IAgentCompletion|null);

            /** Response presenceInfo */
            presenceInfo?: (muster.v1.IPresenceInfo|null);

            /** Response multica */
            multica?: (muster.v1.IMulticaStatus|null);

            /** Response multicaPage */
            multicaPage?: (muster.v1.IMulticaPage|null);

            /** Response multicaService */
            multicaService?: (muster.v1.IMulticaService|null);

            /** Response vision */
            vision?: (muster.v1.IVisionStatus|null);

            /** Response voiceInput */
            voiceInput?: (muster.v1.IVoiceInputStatus|null);

            /** Response transcript */
            transcript?: (muster.v1.ITranscript|null);

            /** Response agentScheduler */
            agentScheduler?: (muster.v1.IAgentSchedulerStatus|null);

            /** Response agentDispatch */
            agentDispatch?: (muster.v1.IAgentDispatchStatus|null);
        }

        /** Represents a Response. */
        class Response implements IResponse {

            /**
             * Constructs a new Response.
             * @param [properties] Properties to set
             */
            constructor(properties?: muster.v1.IResponse);

            /** Response error. */
            public error?: (muster.v1.IError|null);

            /** Response ack. */
            public ack?: (muster.v1.IAck|null);

            /** Response opResult. */
            public opResult?: (muster.v1.IOpResult|null);

            /** Response deviceInfo. */
            public deviceInfo?: (muster.v1.IDeviceInfo|null);

            /** Response debugText. */
            public debugText?: (muster.v1.IDebugText|null);

            /** Response lockedUseChallenge. */
            public lockedUseChallenge?: (muster.v1.ILockedUseChallenge|null);

            /** Response networkStatus. */
            public networkStatus?: (muster.v1.INetworkStatus|null);

            /** Response inviteText. */
            public inviteText?: (muster.v1.IInviteText|null);

            /** Response pendingJoins. */
            public pendingJoins?: (muster.v1.IPendingJoins|null);

            /** Response policy. */
            public policy?: (muster.v1.IPolicy|null);

            /** Response terminalSessions. */
            public terminalSessions?: (muster.v1.ITerminalSessionList|null);

            /** Response terminalSession. */
            public terminalSession?: (muster.v1.ITerminalSession|null);

            /** Response terminalLines. */
            public terminalLines?: (muster.v1.ITerminalLines|null);

            /** Response terminalRuns. */
            public terminalRuns?: (muster.v1.ITerminalRunList|null);

            /** Response agentSessions. */
            public agentSessions?: (muster.v1.IAgentSessionPage|null);

            /** Response agentMessages. */
            public agentMessages?: (muster.v1.IAgentMessagePage|null);

            /** Response agentSession. */
            public agentSession?: (muster.v1.IAgentSession|null);

            /** Response fileList. */
            public fileList?: (muster.v1.IFileList|null);

            /** Response fileContent. */
            public fileContent?: (muster.v1.IFileContent|null);

            /** Response gitLog. */
            public gitLog?: (muster.v1.IGitLog|null);

            /** Response browserStatus. */
            public browserStatus?: (muster.v1.IBrowserStatus|null);

            /** Response agentChats. */
            public agentChats?: (muster.v1.IAgentChatCatalog|null);

            /** Response agentChatOptions. */
            public agentChatOptions?: (muster.v1.IAgentChatOptions|null);

            /** Response diagnosticsSaved. */
            public diagnosticsSaved?: (muster.v1.IDiagnosticsSaved|null);

            /** Response agentSideAnswer. */
            public agentSideAnswer?: (muster.v1.IAgentSideAnswer|null);

            /** Response agentCompletion. */
            public agentCompletion?: (muster.v1.IAgentCompletion|null);

            /** Response presenceInfo. */
            public presenceInfo?: (muster.v1.IPresenceInfo|null);

            /** Response multica. */
            public multica?: (muster.v1.IMulticaStatus|null);

            /** Response multicaPage. */
            public multicaPage?: (muster.v1.IMulticaPage|null);

            /** Response multicaService. */
            public multicaService?: (muster.v1.IMulticaService|null);

            /** Response vision. */
            public vision?: (muster.v1.IVisionStatus|null);

            /** Response voiceInput. */
            public voiceInput?: (muster.v1.IVoiceInputStatus|null);

            /** Response transcript. */
            public transcript?: (muster.v1.ITranscript|null);

            /** Response agentScheduler. */
            public agentScheduler?: (muster.v1.IAgentSchedulerStatus|null);

            /** Response agentDispatch. */
            public agentDispatch?: (muster.v1.IAgentDispatchStatus|null);

            /** Response resp. */
            public resp?: ("error"|"ack"|"opResult"|"deviceInfo"|"debugText"|"lockedUseChallenge"|"networkStatus"|"inviteText"|"pendingJoins"|"policy"|"terminalSessions"|"terminalSession"|"terminalLines"|"terminalRuns"|"agentSessions"|"agentMessages"|"agentSession"|"fileList"|"fileContent"|"gitLog"|"browserStatus"|"agentChats"|"agentChatOptions"|"diagnosticsSaved"|"agentSideAnswer"|"agentCompletion"|"presenceInfo"|"multica"|"multicaPage"|"multicaService"|"vision"|"voiceInput"|"transcript"|"agentScheduler"|"agentDispatch");

            /**
             * Creates a new Response instance using the specified properties.
             * @param [properties] Properties to set
             * @returns Response instance
             */
            public static create(properties?: muster.v1.IResponse): muster.v1.Response;

            /**
             * Encodes the specified Response message. Does not implicitly {@link muster.v1.Response.verify|verify} messages.
             * @param message Response message or plain object to encode
             * @param [writer] Writer to encode to
             * @returns Writer
             */
            public static encode(message: muster.v1.IResponse, writer?: $protobuf.Writer): $protobuf.Writer;

            /**
             * Decodes a Response message from the specified reader or buffer.
             * @param reader Reader or buffer to decode from
             * @param [length] Message length if known beforehand
             * @returns Response
             * @throws {Error} If the payload is not a reader or valid buffer
             * @throws {$protobuf.util.ProtocolError} If required fields are missing
             */
            public static decode(reader: ($protobuf.Reader|Uint8Array), length?: number): muster.v1.Response;

            /**
             * Gets the default type url for Response
             * @param [typeUrlPrefix] your custom typeUrlPrefix(default "type.googleapis.com")
             * @returns The default type url
             */
            public static getTypeUrl(typeUrlPrefix?: string): string;
        }

        /** Properties of an Event. */
        interface IEvent {

            /** Event deviceState */
            deviceState?: (muster.v1.IDeviceState|null);

            /** Event networkStatus */
            networkStatus?: (muster.v1.INetworkStatus|null);

            /** Event policy */
            policy?: (muster.v1.IPolicy|null);

            /** Event joinProgress */
            joinProgress?: (muster.v1.IJoinProgress|null);

            /** Event terminalSessions */
            terminalSessions?: (muster.v1.ITerminalSessionList|null);

            /** Event terminalFrame */
            terminalFrame?: (muster.v1.ITerminalFrame|null);

            /** Event agentEvent */
            agentEvent?: (muster.v1.IAgentEvent|null);

            /** Event desktopSession */
            desktopSession?: (muster.v1.IDesktopSessionProgress|null);

            /** Event desktopVideo */
            desktopVideo?: (Uint8Array|null);

            /** Event desktopFrame */
            desktopFrame?: (Uint8Array|null);

            /** Event desktopUpdateReady */
            desktopUpdateReady?: (muster.v1.IAck|null);

            /** Event forwardOpened */
            forwardOpened?: (muster.v1.IForwardOpened|null);

            /** Event rpcTiming */
            rpcTiming?: (muster.v1.IRpcTiming|null);
        }

        /** Represents an Event. */
        class Event implements IEvent {

            /**
             * Constructs a new Event.
             * @param [properties] Properties to set
             */
            constructor(properties?: muster.v1.IEvent);

            /** Event deviceState. */
            public deviceState?: (muster.v1.IDeviceState|null);

            /** Event networkStatus. */
            public networkStatus?: (muster.v1.INetworkStatus|null);

            /** Event policy. */
            public policy?: (muster.v1.IPolicy|null);

            /** Event joinProgress. */
            public joinProgress?: (muster.v1.IJoinProgress|null);

            /** Event terminalSessions. */
            public terminalSessions?: (muster.v1.ITerminalSessionList|null);

            /** Event terminalFrame. */
            public terminalFrame?: (muster.v1.ITerminalFrame|null);

            /** Event agentEvent. */
            public agentEvent?: (muster.v1.IAgentEvent|null);

            /** Event desktopSession. */
            public desktopSession?: (muster.v1.IDesktopSessionProgress|null);

            /** Event desktopVideo. */
            public desktopVideo?: (Uint8Array|null);

            /** Event desktopFrame. */
            public desktopFrame?: (Uint8Array|null);

            /** Event desktopUpdateReady. */
            public desktopUpdateReady?: (muster.v1.IAck|null);

            /** Event forwardOpened. */
            public forwardOpened?: (muster.v1.IForwardOpened|null);

            /** Event rpcTiming. */
            public rpcTiming?: (muster.v1.IRpcTiming|null);

            /** Event ev. */
            public ev?: ("deviceState"|"networkStatus"|"policy"|"joinProgress"|"terminalSessions"|"terminalFrame"|"agentEvent"|"desktopSession"|"desktopVideo"|"desktopFrame"|"desktopUpdateReady"|"forwardOpened"|"rpcTiming");

            /**
             * Creates a new Event instance using the specified properties.
             * @param [properties] Properties to set
             * @returns Event instance
             */
            public static create(properties?: muster.v1.IEvent): muster.v1.Event;

            /**
             * Encodes the specified Event message. Does not implicitly {@link muster.v1.Event.verify|verify} messages.
             * @param message Event message or plain object to encode
             * @param [writer] Writer to encode to
             * @returns Writer
             */
            public static encode(message: muster.v1.IEvent, writer?: $protobuf.Writer): $protobuf.Writer;

            /**
             * Decodes an Event message from the specified reader or buffer.
             * @param reader Reader or buffer to decode from
             * @param [length] Message length if known beforehand
             * @returns Event
             * @throws {Error} If the payload is not a reader or valid buffer
             * @throws {$protobuf.util.ProtocolError} If required fields are missing
             */
            public static decode(reader: ($protobuf.Reader|Uint8Array), length?: number): muster.v1.Event;

            /**
             * Gets the default type url for Event
             * @param [typeUrlPrefix] your custom typeUrlPrefix(default "type.googleapis.com")
             * @returns The default type url
             */
            public static getTypeUrl(typeUrlPrefix?: string): string;
        }

        /** Properties of a RpcTiming. */
        interface IRpcTiming {

            /** RpcTiming phase */
            phase?: (muster.v1.RpcTiming.Phase|null);

            /** RpcTiming elapsedUs */
            elapsedUs?: (number|Long|null);

            /** RpcTiming reusedConnection */
            reusedConnection?: (boolean|null);

            /** RpcTiming diagnosticId */
            diagnosticId?: (string|null);
        }

        /** Represents a RpcTiming. */
        class RpcTiming implements IRpcTiming {

            /**
             * Constructs a new RpcTiming.
             * @param [properties] Properties to set
             */
            constructor(properties?: muster.v1.IRpcTiming);

            /** RpcTiming phase. */
            public phase: muster.v1.RpcTiming.Phase;

            /** RpcTiming elapsedUs. */
            public elapsedUs: (number|Long);

            /** RpcTiming reusedConnection. */
            public reusedConnection: boolean;

            /** RpcTiming diagnosticId. */
            public diagnosticId: string;

            /**
             * Creates a new RpcTiming instance using the specified properties.
             * @param [properties] Properties to set
             * @returns RpcTiming instance
             */
            public static create(properties?: muster.v1.IRpcTiming): muster.v1.RpcTiming;

            /**
             * Encodes the specified RpcTiming message. Does not implicitly {@link muster.v1.RpcTiming.verify|verify} messages.
             * @param message RpcTiming message or plain object to encode
             * @param [writer] Writer to encode to
             * @returns Writer
             */
            public static encode(message: muster.v1.IRpcTiming, writer?: $protobuf.Writer): $protobuf.Writer;

            /**
             * Decodes a RpcTiming message from the specified reader or buffer.
             * @param reader Reader or buffer to decode from
             * @param [length] Message length if known beforehand
             * @returns RpcTiming
             * @throws {Error} If the payload is not a reader or valid buffer
             * @throws {$protobuf.util.ProtocolError} If required fields are missing
             */
            public static decode(reader: ($protobuf.Reader|Uint8Array), length?: number): muster.v1.RpcTiming;

            /**
             * Gets the default type url for RpcTiming
             * @param [typeUrlPrefix] your custom typeUrlPrefix(default "type.googleapis.com")
             * @returns The default type url
             */
            public static getTypeUrl(typeUrlPrefix?: string): string;
        }

        namespace RpcTiming {

            /** Phase enum. */
            enum Phase {
                UNSPECIFIED = 0,
                POOL_READY = 1,
                STREAM_ALLOCATED = 2,
                SERVICE_READY = 3,
                SERVER_RECEIVED = 4,
                SERVER_FINISHED = 5
            }
        }

        /** Properties of a DeviceInfoRequest. */
        interface IDeviceInfoRequest {
        }

        /** Represents a DeviceInfoRequest. */
        class DeviceInfoRequest implements IDeviceInfoRequest {

            /**
             * Constructs a new DeviceInfoRequest.
             * @param [properties] Properties to set
             */
            constructor(properties?: muster.v1.IDeviceInfoRequest);

            /**
             * Creates a new DeviceInfoRequest instance using the specified properties.
             * @param [properties] Properties to set
             * @returns DeviceInfoRequest instance
             */
            public static create(properties?: muster.v1.IDeviceInfoRequest): muster.v1.DeviceInfoRequest;

            /**
             * Encodes the specified DeviceInfoRequest message. Does not implicitly {@link muster.v1.DeviceInfoRequest.verify|verify} messages.
             * @param message DeviceInfoRequest message or plain object to encode
             * @param [writer] Writer to encode to
             * @returns Writer
             */
            public static encode(message: muster.v1.IDeviceInfoRequest, writer?: $protobuf.Writer): $protobuf.Writer;

            /**
             * Decodes a DeviceInfoRequest message from the specified reader or buffer.
             * @param reader Reader or buffer to decode from
             * @param [length] Message length if known beforehand
             * @returns DeviceInfoRequest
             * @throws {Error} If the payload is not a reader or valid buffer
             * @throws {$protobuf.util.ProtocolError} If required fields are missing
             */
            public static decode(reader: ($protobuf.Reader|Uint8Array), length?: number): muster.v1.DeviceInfoRequest;

            /**
             * Gets the default type url for DeviceInfoRequest
             * @param [typeUrlPrefix] your custom typeUrlPrefix(default "type.googleapis.com")
             * @returns The default type url
             */
            public static getTypeUrl(typeUrlPrefix?: string): string;
        }

        /** Properties of a DesktopUpdateLeaseRequest. */
        interface IDesktopUpdateLeaseRequest {
        }

        /** Represents a DesktopUpdateLeaseRequest. */
        class DesktopUpdateLeaseRequest implements IDesktopUpdateLeaseRequest {

            /**
             * Constructs a new DesktopUpdateLeaseRequest.
             * @param [properties] Properties to set
             */
            constructor(properties?: muster.v1.IDesktopUpdateLeaseRequest);

            /**
             * Creates a new DesktopUpdateLeaseRequest instance using the specified properties.
             * @param [properties] Properties to set
             * @returns DesktopUpdateLeaseRequest instance
             */
            public static create(properties?: muster.v1.IDesktopUpdateLeaseRequest): muster.v1.DesktopUpdateLeaseRequest;

            /**
             * Encodes the specified DesktopUpdateLeaseRequest message. Does not implicitly {@link muster.v1.DesktopUpdateLeaseRequest.verify|verify} messages.
             * @param message DesktopUpdateLeaseRequest message or plain object to encode
             * @param [writer] Writer to encode to
             * @returns Writer
             */
            public static encode(message: muster.v1.IDesktopUpdateLeaseRequest, writer?: $protobuf.Writer): $protobuf.Writer;

            /**
             * Decodes a DesktopUpdateLeaseRequest message from the specified reader or buffer.
             * @param reader Reader or buffer to decode from
             * @param [length] Message length if known beforehand
             * @returns DesktopUpdateLeaseRequest
             * @throws {Error} If the payload is not a reader or valid buffer
             * @throws {$protobuf.util.ProtocolError} If required fields are missing
             */
            public static decode(reader: ($protobuf.Reader|Uint8Array), length?: number): muster.v1.DesktopUpdateLeaseRequest;

            /**
             * Gets the default type url for DesktopUpdateLeaseRequest
             * @param [typeUrlPrefix] your custom typeUrlPrefix(default "type.googleapis.com")
             * @returns The default type url
             */
            public static getTypeUrl(typeUrlPrefix?: string): string;
        }

        /** Properties of a NetworkRefreshRequest. */
        interface INetworkRefreshRequest {
        }

        /** Represents a NetworkRefreshRequest. */
        class NetworkRefreshRequest implements INetworkRefreshRequest {

            /**
             * Constructs a new NetworkRefreshRequest.
             * @param [properties] Properties to set
             */
            constructor(properties?: muster.v1.INetworkRefreshRequest);

            /**
             * Creates a new NetworkRefreshRequest instance using the specified properties.
             * @param [properties] Properties to set
             * @returns NetworkRefreshRequest instance
             */
            public static create(properties?: muster.v1.INetworkRefreshRequest): muster.v1.NetworkRefreshRequest;

            /**
             * Encodes the specified NetworkRefreshRequest message. Does not implicitly {@link muster.v1.NetworkRefreshRequest.verify|verify} messages.
             * @param message NetworkRefreshRequest message or plain object to encode
             * @param [writer] Writer to encode to
             * @returns Writer
             */
            public static encode(message: muster.v1.INetworkRefreshRequest, writer?: $protobuf.Writer): $protobuf.Writer;

            /**
             * Decodes a NetworkRefreshRequest message from the specified reader or buffer.
             * @param reader Reader or buffer to decode from
             * @param [length] Message length if known beforehand
             * @returns NetworkRefreshRequest
             * @throws {Error} If the payload is not a reader or valid buffer
             * @throws {$protobuf.util.ProtocolError} If required fields are missing
             */
            public static decode(reader: ($protobuf.Reader|Uint8Array), length?: number): muster.v1.NetworkRefreshRequest;

            /**
             * Gets the default type url for NetworkRefreshRequest
             * @param [typeUrlPrefix] your custom typeUrlPrefix(default "type.googleapis.com")
             * @returns The default type url
             */
            public static getTypeUrl(typeUrlPrefix?: string): string;
        }

        /** DesktopAccess enum. */
        enum DesktopAccess {
            DESKTOP_ACCESS_NONE = 0,
            DESKTOP_ACCESS_VIEW = 1,
            DESKTOP_ACCESS_MOUSE = 2
        }

        /** Properties of a DesktopStreamSettings. */
        interface IDesktopStreamSettings {

            /** DesktopStreamSettings longEdge */
            longEdge?: (number|null);

            /** DesktopStreamSettings fps */
            fps?: (number|null);

            /** DesktopStreamSettings bitrateKbps */
            bitrateKbps?: (number|null);

            /** DesktopStreamSettings jpegQuality */
            jpegQuality?: (number|null);

            /** DesktopStreamSettings showCursor */
            showCursor?: (boolean|null);
        }

        /** Represents a DesktopStreamSettings. */
        class DesktopStreamSettings implements IDesktopStreamSettings {

            /**
             * Constructs a new DesktopStreamSettings.
             * @param [properties] Properties to set
             */
            constructor(properties?: muster.v1.IDesktopStreamSettings);

            /** DesktopStreamSettings longEdge. */
            public longEdge: number;

            /** DesktopStreamSettings fps. */
            public fps: number;

            /** DesktopStreamSettings bitrateKbps. */
            public bitrateKbps: number;

            /** DesktopStreamSettings jpegQuality. */
            public jpegQuality: number;

            /** DesktopStreamSettings showCursor. */
            public showCursor: boolean;

            /**
             * Creates a new DesktopStreamSettings instance using the specified properties.
             * @param [properties] Properties to set
             * @returns DesktopStreamSettings instance
             */
            public static create(properties?: muster.v1.IDesktopStreamSettings): muster.v1.DesktopStreamSettings;

            /**
             * Encodes the specified DesktopStreamSettings message. Does not implicitly {@link muster.v1.DesktopStreamSettings.verify|verify} messages.
             * @param message DesktopStreamSettings message or plain object to encode
             * @param [writer] Writer to encode to
             * @returns Writer
             */
            public static encode(message: muster.v1.IDesktopStreamSettings, writer?: $protobuf.Writer): $protobuf.Writer;

            /**
             * Decodes a DesktopStreamSettings message from the specified reader or buffer.
             * @param reader Reader or buffer to decode from
             * @param [length] Message length if known beforehand
             * @returns DesktopStreamSettings
             * @throws {Error} If the payload is not a reader or valid buffer
             * @throws {$protobuf.util.ProtocolError} If required fields are missing
             */
            public static decode(reader: ($protobuf.Reader|Uint8Array), length?: number): muster.v1.DesktopStreamSettings;

            /**
             * Gets the default type url for DesktopStreamSettings
             * @param [typeUrlPrefix] your custom typeUrlPrefix(default "type.googleapis.com")
             * @returns The default type url
             */
            public static getTypeUrl(typeUrlPrefix?: string): string;
        }

        /** Properties of a ConfiguredDesktopViewer. */
        interface IConfiguredDesktopViewer {

            /** ConfiguredDesktopViewer session */
            session?: (number|Long|null);

            /** ConfiguredDesktopViewer settings */
            settings?: (muster.v1.IDesktopStreamSettings|null);
        }

        /** Represents a ConfiguredDesktopViewer. */
        class ConfiguredDesktopViewer implements IConfiguredDesktopViewer {

            /**
             * Constructs a new ConfiguredDesktopViewer.
             * @param [properties] Properties to set
             */
            constructor(properties?: muster.v1.IConfiguredDesktopViewer);

            /** ConfiguredDesktopViewer session. */
            public session: (number|Long);

            /** ConfiguredDesktopViewer settings. */
            public settings?: (muster.v1.IDesktopStreamSettings|null);

            /**
             * Creates a new ConfiguredDesktopViewer instance using the specified properties.
             * @param [properties] Properties to set
             * @returns ConfiguredDesktopViewer instance
             */
            public static create(properties?: muster.v1.IConfiguredDesktopViewer): muster.v1.ConfiguredDesktopViewer;

            /**
             * Encodes the specified ConfiguredDesktopViewer message. Does not implicitly {@link muster.v1.ConfiguredDesktopViewer.verify|verify} messages.
             * @param message ConfiguredDesktopViewer message or plain object to encode
             * @param [writer] Writer to encode to
             * @returns Writer
             */
            public static encode(message: muster.v1.IConfiguredDesktopViewer, writer?: $protobuf.Writer): $protobuf.Writer;

            /**
             * Decodes a ConfiguredDesktopViewer message from the specified reader or buffer.
             * @param reader Reader or buffer to decode from
             * @param [length] Message length if known beforehand
             * @returns ConfiguredDesktopViewer
             * @throws {Error} If the payload is not a reader or valid buffer
             * @throws {$protobuf.util.ProtocolError} If required fields are missing
             */
            public static decode(reader: ($protobuf.Reader|Uint8Array), length?: number): muster.v1.ConfiguredDesktopViewer;

            /**
             * Gets the default type url for ConfiguredDesktopViewer
             * @param [typeUrlPrefix] your custom typeUrlPrefix(default "type.googleapis.com")
             * @returns The default type url
             */
            public static getTypeUrl(typeUrlPrefix?: string): string;
        }

        /** Properties of a DesktopSessionRequest. */
        interface IDesktopSessionRequest {

            /** DesktopSessionRequest device */
            device?: (string|null);

            /** DesktopSessionRequest shareView */
            shareView?: (muster.v1.IAck|null);

            /** DesktopSessionRequest shareMouse */
            shareMouse?: (muster.v1.IAck|null);

            /** DesktopSessionRequest viewInWindow */
            viewInWindow?: (number|Long|null);

            /** DesktopSessionRequest viewVideo */
            viewVideo?: (muster.v1.IConfiguredDesktopViewer|null);

            /** DesktopSessionRequest viewConfigured */
            viewConfigured?: (muster.v1.IConfiguredDesktopViewer|null);

            /** DesktopSessionRequest viewNative */
            viewNative?: (number|Long|null);

            /** DesktopSessionRequest keyboard */
            keyboard?: (muster.v1.IDesktopKeyboard|null);

            /** DesktopSessionRequest pointer */
            pointer?: (muster.v1.IDesktopPointer|null);

            /** DesktopSessionRequest confirmTakeover */
            confirmTakeover?: (number|Long|null);

            /** DesktopSessionRequest rememberAccess */
            rememberAccess?: (muster.v1.DesktopAccess|null);
        }

        /** Represents a DesktopSessionRequest. */
        class DesktopSessionRequest implements IDesktopSessionRequest {

            /**
             * Constructs a new DesktopSessionRequest.
             * @param [properties] Properties to set
             */
            constructor(properties?: muster.v1.IDesktopSessionRequest);

            /** DesktopSessionRequest device. */
            public device: string;

            /** DesktopSessionRequest shareView. */
            public shareView?: (muster.v1.IAck|null);

            /** DesktopSessionRequest shareMouse. */
            public shareMouse?: (muster.v1.IAck|null);

            /** DesktopSessionRequest viewInWindow. */
            public viewInWindow?: (number|Long|null);

            /** DesktopSessionRequest viewVideo. */
            public viewVideo?: (muster.v1.IConfiguredDesktopViewer|null);

            /** DesktopSessionRequest viewConfigured. */
            public viewConfigured?: (muster.v1.IConfiguredDesktopViewer|null);

            /** DesktopSessionRequest viewNative. */
            public viewNative?: (number|Long|null);

            /** DesktopSessionRequest keyboard. */
            public keyboard?: (muster.v1.IDesktopKeyboard|null);

            /** DesktopSessionRequest pointer. */
            public pointer?: (muster.v1.IDesktopPointer|null);

            /** DesktopSessionRequest confirmTakeover. */
            public confirmTakeover?: (number|Long|null);

            /** DesktopSessionRequest rememberAccess. */
            public rememberAccess?: (muster.v1.DesktopAccess|null);

            /** DesktopSessionRequest action. */
            public action?: ("shareView"|"shareMouse"|"viewInWindow"|"viewVideo"|"viewConfigured"|"viewNative"|"keyboard"|"pointer"|"confirmTakeover"|"rememberAccess");

            /**
             * Creates a new DesktopSessionRequest instance using the specified properties.
             * @param [properties] Properties to set
             * @returns DesktopSessionRequest instance
             */
            public static create(properties?: muster.v1.IDesktopSessionRequest): muster.v1.DesktopSessionRequest;

            /**
             * Encodes the specified DesktopSessionRequest message. Does not implicitly {@link muster.v1.DesktopSessionRequest.verify|verify} messages.
             * @param message DesktopSessionRequest message or plain object to encode
             * @param [writer] Writer to encode to
             * @returns Writer
             */
            public static encode(message: muster.v1.IDesktopSessionRequest, writer?: $protobuf.Writer): $protobuf.Writer;

            /**
             * Decodes a DesktopSessionRequest message from the specified reader or buffer.
             * @param reader Reader or buffer to decode from
             * @param [length] Message length if known beforehand
             * @returns DesktopSessionRequest
             * @throws {Error} If the payload is not a reader or valid buffer
             * @throws {$protobuf.util.ProtocolError} If required fields are missing
             */
            public static decode(reader: ($protobuf.Reader|Uint8Array), length?: number): muster.v1.DesktopSessionRequest;

            /**
             * Gets the default type url for DesktopSessionRequest
             * @param [typeUrlPrefix] your custom typeUrlPrefix(default "type.googleapis.com")
             * @returns The default type url
             */
            public static getTypeUrl(typeUrlPrefix?: string): string;
        }

        /** Properties of a DesktopPointer. */
        interface IDesktopPointer {

            /** DesktopPointer session */
            session?: (number|Long|null);

            /** DesktopPointer kind */
            kind?: (muster.v1.DesktopPointer.Kind|null);

            /** DesktopPointer x */
            x?: (number|null);

            /** DesktopPointer y */
            y?: (number|null);

            /** DesktopPointer scroll */
            scroll?: (number|null);
        }

        /** Represents a DesktopPointer. */
        class DesktopPointer implements IDesktopPointer {

            /**
             * Constructs a new DesktopPointer.
             * @param [properties] Properties to set
             */
            constructor(properties?: muster.v1.IDesktopPointer);

            /** DesktopPointer session. */
            public session: (number|Long);

            /** DesktopPointer kind. */
            public kind: muster.v1.DesktopPointer.Kind;

            /** DesktopPointer x. */
            public x: number;

            /** DesktopPointer y. */
            public y: number;

            /** DesktopPointer scroll. */
            public scroll: number;

            /**
             * Creates a new DesktopPointer instance using the specified properties.
             * @param [properties] Properties to set
             * @returns DesktopPointer instance
             */
            public static create(properties?: muster.v1.IDesktopPointer): muster.v1.DesktopPointer;

            /**
             * Encodes the specified DesktopPointer message. Does not implicitly {@link muster.v1.DesktopPointer.verify|verify} messages.
             * @param message DesktopPointer message or plain object to encode
             * @param [writer] Writer to encode to
             * @returns Writer
             */
            public static encode(message: muster.v1.IDesktopPointer, writer?: $protobuf.Writer): $protobuf.Writer;

            /**
             * Decodes a DesktopPointer message from the specified reader or buffer.
             * @param reader Reader or buffer to decode from
             * @param [length] Message length if known beforehand
             * @returns DesktopPointer
             * @throws {Error} If the payload is not a reader or valid buffer
             * @throws {$protobuf.util.ProtocolError} If required fields are missing
             */
            public static decode(reader: ($protobuf.Reader|Uint8Array), length?: number): muster.v1.DesktopPointer;

            /**
             * Gets the default type url for DesktopPointer
             * @param [typeUrlPrefix] your custom typeUrlPrefix(default "type.googleapis.com")
             * @returns The default type url
             */
            public static getTypeUrl(typeUrlPrefix?: string): string;
        }

        namespace DesktopPointer {

            /** Kind enum. */
            enum Kind {
                MOVE = 0,
                PRIMARY = 1,
                SECONDARY = 2,
                SCROLL = 3,
                DRAG_START = 4,
                DRAG_MOVE = 5,
                DRAG_END = 6
            }
        }

        /** Properties of a DesktopKeyboard. */
        interface IDesktopKeyboard {

            /** DesktopKeyboard session */
            session?: (number|Long|null);

            /** DesktopKeyboard text */
            text?: (string|null);

            /** DesktopKeyboard key */
            key?: (muster.v1.DesktopKeyboard.Key|null);

            /** DesktopKeyboard stroke */
            stroke?: (muster.v1.DesktopKeyboard.IStroke|null);
        }

        /** Represents a DesktopKeyboard. */
        class DesktopKeyboard implements IDesktopKeyboard {

            /**
             * Constructs a new DesktopKeyboard.
             * @param [properties] Properties to set
             */
            constructor(properties?: muster.v1.IDesktopKeyboard);

            /** DesktopKeyboard session. */
            public session: (number|Long);

            /** DesktopKeyboard text. */
            public text?: (string|null);

            /** DesktopKeyboard key. */
            public key?: (muster.v1.DesktopKeyboard.Key|null);

            /** DesktopKeyboard stroke. */
            public stroke?: (muster.v1.DesktopKeyboard.IStroke|null);

            /** DesktopKeyboard input. */
            public input?: ("text"|"key"|"stroke");

            /**
             * Creates a new DesktopKeyboard instance using the specified properties.
             * @param [properties] Properties to set
             * @returns DesktopKeyboard instance
             */
            public static create(properties?: muster.v1.IDesktopKeyboard): muster.v1.DesktopKeyboard;

            /**
             * Encodes the specified DesktopKeyboard message. Does not implicitly {@link muster.v1.DesktopKeyboard.verify|verify} messages.
             * @param message DesktopKeyboard message or plain object to encode
             * @param [writer] Writer to encode to
             * @returns Writer
             */
            public static encode(message: muster.v1.IDesktopKeyboard, writer?: $protobuf.Writer): $protobuf.Writer;

            /**
             * Decodes a DesktopKeyboard message from the specified reader or buffer.
             * @param reader Reader or buffer to decode from
             * @param [length] Message length if known beforehand
             * @returns DesktopKeyboard
             * @throws {Error} If the payload is not a reader or valid buffer
             * @throws {$protobuf.util.ProtocolError} If required fields are missing
             */
            public static decode(reader: ($protobuf.Reader|Uint8Array), length?: number): muster.v1.DesktopKeyboard;

            /**
             * Gets the default type url for DesktopKeyboard
             * @param [typeUrlPrefix] your custom typeUrlPrefix(default "type.googleapis.com")
             * @returns The default type url
             */
            public static getTypeUrl(typeUrlPrefix?: string): string;
        }

        namespace DesktopKeyboard {

            /** Key enum. */
            enum Key {
                UNSPECIFIED = 0,
                BACKSPACE = 1,
                RETURN = 2,
                ESCAPE = 3
            }

            /** Properties of a Stroke. */
            interface IStroke {

                /** Stroke code */
                code?: (number|null);

                /** Stroke down */
                down?: (boolean|null);

                /** Stroke modifiers */
                modifiers?: (number|null);
            }

            /** Represents a Stroke. */
            class Stroke implements IStroke {

                /**
                 * Constructs a new Stroke.
                 * @param [properties] Properties to set
                 */
                constructor(properties?: muster.v1.DesktopKeyboard.IStroke);

                /** Stroke code. */
                public code: number;

                /** Stroke down. */
                public down: boolean;

                /** Stroke modifiers. */
                public modifiers: number;

                /**
                 * Creates a new Stroke instance using the specified properties.
                 * @param [properties] Properties to set
                 * @returns Stroke instance
                 */
                public static create(properties?: muster.v1.DesktopKeyboard.IStroke): muster.v1.DesktopKeyboard.Stroke;

                /**
                 * Encodes the specified Stroke message. Does not implicitly {@link muster.v1.DesktopKeyboard.Stroke.verify|verify} messages.
                 * @param message Stroke message or plain object to encode
                 * @param [writer] Writer to encode to
                 * @returns Writer
                 */
                public static encode(message: muster.v1.DesktopKeyboard.IStroke, writer?: $protobuf.Writer): $protobuf.Writer;

                /**
                 * Decodes a Stroke message from the specified reader or buffer.
                 * @param reader Reader or buffer to decode from
                 * @param [length] Message length if known beforehand
                 * @returns Stroke
                 * @throws {Error} If the payload is not a reader or valid buffer
                 * @throws {$protobuf.util.ProtocolError} If required fields are missing
                 */
                public static decode(reader: ($protobuf.Reader|Uint8Array), length?: number): muster.v1.DesktopKeyboard.Stroke;

                /**
                 * Gets the default type url for Stroke
                 * @param [typeUrlPrefix] your custom typeUrlPrefix(default "type.googleapis.com")
                 * @returns The default type url
                 */
                public static getTypeUrl(typeUrlPrefix?: string): string;
            }
        }

        /** Properties of a DesktopSessionProgress. */
        interface IDesktopSessionProgress {

            /** DesktopSessionProgress phase */
            phase?: (muster.v1.DesktopSessionProgress.Phase|null);

            /** DesktopSessionProgress takeover */
            takeover?: (muster.v1.IDesktopTakeoverPrompt|null);

            /** DesktopSessionProgress mouse */
            mouse?: (boolean|null);

            /** DesktopSessionProgress keyboard */
            keyboard?: (boolean|null);
        }

        /** Represents a DesktopSessionProgress. */
        class DesktopSessionProgress implements IDesktopSessionProgress {

            /**
             * Constructs a new DesktopSessionProgress.
             * @param [properties] Properties to set
             */
            constructor(properties?: muster.v1.IDesktopSessionProgress);

            /** DesktopSessionProgress phase. */
            public phase: muster.v1.DesktopSessionProgress.Phase;

            /** DesktopSessionProgress takeover. */
            public takeover?: (muster.v1.IDesktopTakeoverPrompt|null);

            /** DesktopSessionProgress mouse. */
            public mouse: boolean;

            /** DesktopSessionProgress keyboard. */
            public keyboard: boolean;

            /**
             * Creates a new DesktopSessionProgress instance using the specified properties.
             * @param [properties] Properties to set
             * @returns DesktopSessionProgress instance
             */
            public static create(properties?: muster.v1.IDesktopSessionProgress): muster.v1.DesktopSessionProgress;

            /**
             * Encodes the specified DesktopSessionProgress message. Does not implicitly {@link muster.v1.DesktopSessionProgress.verify|verify} messages.
             * @param message DesktopSessionProgress message or plain object to encode
             * @param [writer] Writer to encode to
             * @returns Writer
             */
            public static encode(message: muster.v1.IDesktopSessionProgress, writer?: $protobuf.Writer): $protobuf.Writer;

            /**
             * Decodes a DesktopSessionProgress message from the specified reader or buffer.
             * @param reader Reader or buffer to decode from
             * @param [length] Message length if known beforehand
             * @returns DesktopSessionProgress
             * @throws {Error} If the payload is not a reader or valid buffer
             * @throws {$protobuf.util.ProtocolError} If required fields are missing
             */
            public static decode(reader: ($protobuf.Reader|Uint8Array), length?: number): muster.v1.DesktopSessionProgress;

            /**
             * Gets the default type url for DesktopSessionProgress
             * @param [typeUrlPrefix] your custom typeUrlPrefix(default "type.googleapis.com")
             * @returns The default type url
             */
            public static getTypeUrl(typeUrlPrefix?: string): string;
        }

        namespace DesktopSessionProgress {

            /** Phase enum. */
            enum Phase {
                OFFERED = 0,
                STARTING = 1,
                VISIBLE = 2,
                OCCUPIED = 3
            }
        }

        /** Properties of a DesktopTakeoverPrompt. */
        interface IDesktopTakeoverPrompt {

            /** DesktopTakeoverPrompt confirmation */
            confirmation?: (number|Long|null);

            /** DesktopTakeoverPrompt controller */
            controller?: (string|null);
        }

        /** Represents a DesktopTakeoverPrompt. */
        class DesktopTakeoverPrompt implements IDesktopTakeoverPrompt {

            /**
             * Constructs a new DesktopTakeoverPrompt.
             * @param [properties] Properties to set
             */
            constructor(properties?: muster.v1.IDesktopTakeoverPrompt);

            /** DesktopTakeoverPrompt confirmation. */
            public confirmation: (number|Long);

            /** DesktopTakeoverPrompt controller. */
            public controller: string;

            /**
             * Creates a new DesktopTakeoverPrompt instance using the specified properties.
             * @param [properties] Properties to set
             * @returns DesktopTakeoverPrompt instance
             */
            public static create(properties?: muster.v1.IDesktopTakeoverPrompt): muster.v1.DesktopTakeoverPrompt;

            /**
             * Encodes the specified DesktopTakeoverPrompt message. Does not implicitly {@link muster.v1.DesktopTakeoverPrompt.verify|verify} messages.
             * @param message DesktopTakeoverPrompt message or plain object to encode
             * @param [writer] Writer to encode to
             * @returns Writer
             */
            public static encode(message: muster.v1.IDesktopTakeoverPrompt, writer?: $protobuf.Writer): $protobuf.Writer;

            /**
             * Decodes a DesktopTakeoverPrompt message from the specified reader or buffer.
             * @param reader Reader or buffer to decode from
             * @param [length] Message length if known beforehand
             * @returns DesktopTakeoverPrompt
             * @throws {Error} If the payload is not a reader or valid buffer
             * @throws {$protobuf.util.ProtocolError} If required fields are missing
             */
            public static decode(reader: ($protobuf.Reader|Uint8Array), length?: number): muster.v1.DesktopTakeoverPrompt;

            /**
             * Gets the default type url for DesktopTakeoverPrompt
             * @param [typeUrlPrefix] your custom typeUrlPrefix(default "type.googleapis.com")
             * @returns The default type url
             */
            public static getTypeUrl(typeUrlPrefix?: string): string;
        }

        /** Properties of a NetworkRetryVnetRequest. */
        interface INetworkRetryVnetRequest {
        }

        /** Represents a NetworkRetryVnetRequest. */
        class NetworkRetryVnetRequest implements INetworkRetryVnetRequest {

            /**
             * Constructs a new NetworkRetryVnetRequest.
             * @param [properties] Properties to set
             */
            constructor(properties?: muster.v1.INetworkRetryVnetRequest);

            /**
             * Creates a new NetworkRetryVnetRequest instance using the specified properties.
             * @param [properties] Properties to set
             * @returns NetworkRetryVnetRequest instance
             */
            public static create(properties?: muster.v1.INetworkRetryVnetRequest): muster.v1.NetworkRetryVnetRequest;

            /**
             * Encodes the specified NetworkRetryVnetRequest message. Does not implicitly {@link muster.v1.NetworkRetryVnetRequest.verify|verify} messages.
             * @param message NetworkRetryVnetRequest message or plain object to encode
             * @param [writer] Writer to encode to
             * @returns Writer
             */
            public static encode(message: muster.v1.INetworkRetryVnetRequest, writer?: $protobuf.Writer): $protobuf.Writer;

            /**
             * Decodes a NetworkRetryVnetRequest message from the specified reader or buffer.
             * @param reader Reader or buffer to decode from
             * @param [length] Message length if known beforehand
             * @returns NetworkRetryVnetRequest
             * @throws {Error} If the payload is not a reader or valid buffer
             * @throws {$protobuf.util.ProtocolError} If required fields are missing
             */
            public static decode(reader: ($protobuf.Reader|Uint8Array), length?: number): muster.v1.NetworkRetryVnetRequest;

            /**
             * Gets the default type url for NetworkRetryVnetRequest
             * @param [typeUrlPrefix] your custom typeUrlPrefix(default "type.googleapis.com")
             * @returns The default type url
             */
            public static getTypeUrl(typeUrlPrefix?: string): string;
        }

        /** Properties of a NetworkReaddressRequest. */
        interface INetworkReaddressRequest {

            /** NetworkReaddressRequest vnetCidr */
            vnetCidr?: (string|null);

            /** NetworkReaddressRequest addresses */
            addresses?: ({ [k: string]: string }|null);
        }

        /** Represents a NetworkReaddressRequest. */
        class NetworkReaddressRequest implements INetworkReaddressRequest {

            /**
             * Constructs a new NetworkReaddressRequest.
             * @param [properties] Properties to set
             */
            constructor(properties?: muster.v1.INetworkReaddressRequest);

            /** NetworkReaddressRequest vnetCidr. */
            public vnetCidr: string;

            /** NetworkReaddressRequest addresses. */
            public addresses: { [k: string]: string };

            /**
             * Creates a new NetworkReaddressRequest instance using the specified properties.
             * @param [properties] Properties to set
             * @returns NetworkReaddressRequest instance
             */
            public static create(properties?: muster.v1.INetworkReaddressRequest): muster.v1.NetworkReaddressRequest;

            /**
             * Encodes the specified NetworkReaddressRequest message. Does not implicitly {@link muster.v1.NetworkReaddressRequest.verify|verify} messages.
             * @param message NetworkReaddressRequest message or plain object to encode
             * @param [writer] Writer to encode to
             * @returns Writer
             */
            public static encode(message: muster.v1.INetworkReaddressRequest, writer?: $protobuf.Writer): $protobuf.Writer;

            /**
             * Decodes a NetworkReaddressRequest message from the specified reader or buffer.
             * @param reader Reader or buffer to decode from
             * @param [length] Message length if known beforehand
             * @returns NetworkReaddressRequest
             * @throws {Error} If the payload is not a reader or valid buffer
             * @throws {$protobuf.util.ProtocolError} If required fields are missing
             */
            public static decode(reader: ($protobuf.Reader|Uint8Array), length?: number): muster.v1.NetworkReaddressRequest;

            /**
             * Gets the default type url for NetworkReaddressRequest
             * @param [typeUrlPrefix] your custom typeUrlPrefix(default "type.googleapis.com")
             * @returns The default type url
             */
            public static getTypeUrl(typeUrlPrefix?: string): string;
        }

        /** Properties of a DeviceWatchRequest. */
        interface IDeviceWatchRequest {
        }

        /** Represents a DeviceWatchRequest. */
        class DeviceWatchRequest implements IDeviceWatchRequest {

            /**
             * Constructs a new DeviceWatchRequest.
             * @param [properties] Properties to set
             */
            constructor(properties?: muster.v1.IDeviceWatchRequest);

            /**
             * Creates a new DeviceWatchRequest instance using the specified properties.
             * @param [properties] Properties to set
             * @returns DeviceWatchRequest instance
             */
            public static create(properties?: muster.v1.IDeviceWatchRequest): muster.v1.DeviceWatchRequest;

            /**
             * Encodes the specified DeviceWatchRequest message. Does not implicitly {@link muster.v1.DeviceWatchRequest.verify|verify} messages.
             * @param message DeviceWatchRequest message or plain object to encode
             * @param [writer] Writer to encode to
             * @returns Writer
             */
            public static encode(message: muster.v1.IDeviceWatchRequest, writer?: $protobuf.Writer): $protobuf.Writer;

            /**
             * Decodes a DeviceWatchRequest message from the specified reader or buffer.
             * @param reader Reader or buffer to decode from
             * @param [length] Message length if known beforehand
             * @returns DeviceWatchRequest
             * @throws {Error} If the payload is not a reader or valid buffer
             * @throws {$protobuf.util.ProtocolError} If required fields are missing
             */
            public static decode(reader: ($protobuf.Reader|Uint8Array), length?: number): muster.v1.DeviceWatchRequest;

            /**
             * Gets the default type url for DeviceWatchRequest
             * @param [typeUrlPrefix] your custom typeUrlPrefix(default "type.googleapis.com")
             * @returns The default type url
             */
            public static getTypeUrl(typeUrlPrefix?: string): string;
        }

        /** Properties of a DeviceInfo. */
        interface IDeviceInfo {

            /** DeviceInfo deviceId */
            deviceId?: (string|null);

            /** DeviceInfo fingerprint */
            fingerprint?: (string|null);

            /** DeviceInfo name */
            name?: (string|null);

            /** DeviceInfo kind */
            kind?: (string|null);

            /** DeviceInfo version */
            version?: (string|null);

            /** DeviceInfo platform */
            platform?: (string|null);

            /** DeviceInfo state */
            state?: (muster.v1.IDeviceState|null);

            /** DeviceInfo services */
            services?: (string[]|null);

            /** DeviceInfo relay */
            relay?: (string|null);

            /** DeviceInfo keyBackend */
            keyBackend?: (string|null);

            /** DeviceInfo keyLabel */
            keyLabel?: (string|null);

            /** DeviceInfo commit */
            commit?: (string|null);
        }

        /** Represents a DeviceInfo. */
        class DeviceInfo implements IDeviceInfo {

            /**
             * Constructs a new DeviceInfo.
             * @param [properties] Properties to set
             */
            constructor(properties?: muster.v1.IDeviceInfo);

            /** DeviceInfo deviceId. */
            public deviceId: string;

            /** DeviceInfo fingerprint. */
            public fingerprint: string;

            /** DeviceInfo name. */
            public name: string;

            /** DeviceInfo kind. */
            public kind: string;

            /** DeviceInfo version. */
            public version: string;

            /** DeviceInfo platform. */
            public platform: string;

            /** DeviceInfo state. */
            public state?: (muster.v1.IDeviceState|null);

            /** DeviceInfo services. */
            public services: string[];

            /** DeviceInfo relay. */
            public relay: string;

            /** DeviceInfo keyBackend. */
            public keyBackend: string;

            /** DeviceInfo keyLabel. */
            public keyLabel: string;

            /** DeviceInfo commit. */
            public commit: string;

            /**
             * Creates a new DeviceInfo instance using the specified properties.
             * @param [properties] Properties to set
             * @returns DeviceInfo instance
             */
            public static create(properties?: muster.v1.IDeviceInfo): muster.v1.DeviceInfo;

            /**
             * Encodes the specified DeviceInfo message. Does not implicitly {@link muster.v1.DeviceInfo.verify|verify} messages.
             * @param message DeviceInfo message or plain object to encode
             * @param [writer] Writer to encode to
             * @returns Writer
             */
            public static encode(message: muster.v1.IDeviceInfo, writer?: $protobuf.Writer): $protobuf.Writer;

            /**
             * Decodes a DeviceInfo message from the specified reader or buffer.
             * @param reader Reader or buffer to decode from
             * @param [length] Message length if known beforehand
             * @returns DeviceInfo
             * @throws {Error} If the payload is not a reader or valid buffer
             * @throws {$protobuf.util.ProtocolError} If required fields are missing
             */
            public static decode(reader: ($protobuf.Reader|Uint8Array), length?: number): muster.v1.DeviceInfo;

            /**
             * Gets the default type url for DeviceInfo
             * @param [typeUrlPrefix] your custom typeUrlPrefix(default "type.googleapis.com")
             * @returns The default type url
             */
            public static getTypeUrl(typeUrlPrefix?: string): string;
        }

        /** Properties of a DeviceRequestAccessibilityRequest. */
        interface IDeviceRequestAccessibilityRequest {
        }

        /** Represents a DeviceRequestAccessibilityRequest. */
        class DeviceRequestAccessibilityRequest implements IDeviceRequestAccessibilityRequest {

            /**
             * Constructs a new DeviceRequestAccessibilityRequest.
             * @param [properties] Properties to set
             */
            constructor(properties?: muster.v1.IDeviceRequestAccessibilityRequest);

            /**
             * Creates a new DeviceRequestAccessibilityRequest instance using the specified properties.
             * @param [properties] Properties to set
             * @returns DeviceRequestAccessibilityRequest instance
             */
            public static create(properties?: muster.v1.IDeviceRequestAccessibilityRequest): muster.v1.DeviceRequestAccessibilityRequest;

            /**
             * Encodes the specified DeviceRequestAccessibilityRequest message. Does not implicitly {@link muster.v1.DeviceRequestAccessibilityRequest.verify|verify} messages.
             * @param message DeviceRequestAccessibilityRequest message or plain object to encode
             * @param [writer] Writer to encode to
             * @returns Writer
             */
            public static encode(message: muster.v1.IDeviceRequestAccessibilityRequest, writer?: $protobuf.Writer): $protobuf.Writer;

            /**
             * Decodes a DeviceRequestAccessibilityRequest message from the specified reader or buffer.
             * @param reader Reader or buffer to decode from
             * @param [length] Message length if known beforehand
             * @returns DeviceRequestAccessibilityRequest
             * @throws {Error} If the payload is not a reader or valid buffer
             * @throws {$protobuf.util.ProtocolError} If required fields are missing
             */
            public static decode(reader: ($protobuf.Reader|Uint8Array), length?: number): muster.v1.DeviceRequestAccessibilityRequest;

            /**
             * Gets the default type url for DeviceRequestAccessibilityRequest
             * @param [typeUrlPrefix] your custom typeUrlPrefix(default "type.googleapis.com")
             * @returns The default type url
             */
            public static getTypeUrl(typeUrlPrefix?: string): string;
        }

        /** Properties of a DeviceRequestAutomationRequest. */
        interface IDeviceRequestAutomationRequest {
        }

        /** Represents a DeviceRequestAutomationRequest. */
        class DeviceRequestAutomationRequest implements IDeviceRequestAutomationRequest {

            /**
             * Constructs a new DeviceRequestAutomationRequest.
             * @param [properties] Properties to set
             */
            constructor(properties?: muster.v1.IDeviceRequestAutomationRequest);

            /**
             * Creates a new DeviceRequestAutomationRequest instance using the specified properties.
             * @param [properties] Properties to set
             * @returns DeviceRequestAutomationRequest instance
             */
            public static create(properties?: muster.v1.IDeviceRequestAutomationRequest): muster.v1.DeviceRequestAutomationRequest;

            /**
             * Encodes the specified DeviceRequestAutomationRequest message. Does not implicitly {@link muster.v1.DeviceRequestAutomationRequest.verify|verify} messages.
             * @param message DeviceRequestAutomationRequest message or plain object to encode
             * @param [writer] Writer to encode to
             * @returns Writer
             */
            public static encode(message: muster.v1.IDeviceRequestAutomationRequest, writer?: $protobuf.Writer): $protobuf.Writer;

            /**
             * Decodes a DeviceRequestAutomationRequest message from the specified reader or buffer.
             * @param reader Reader or buffer to decode from
             * @param [length] Message length if known beforehand
             * @returns DeviceRequestAutomationRequest
             * @throws {Error} If the payload is not a reader or valid buffer
             * @throws {$protobuf.util.ProtocolError} If required fields are missing
             */
            public static decode(reader: ($protobuf.Reader|Uint8Array), length?: number): muster.v1.DeviceRequestAutomationRequest;

            /**
             * Gets the default type url for DeviceRequestAutomationRequest
             * @param [typeUrlPrefix] your custom typeUrlPrefix(default "type.googleapis.com")
             * @returns The default type url
             */
            public static getTypeUrl(typeUrlPrefix?: string): string;
        }

        /** Properties of a DeviceRequestScreenRecordingRequest. */
        interface IDeviceRequestScreenRecordingRequest {
        }

        /** Represents a DeviceRequestScreenRecordingRequest. */
        class DeviceRequestScreenRecordingRequest implements IDeviceRequestScreenRecordingRequest {

            /**
             * Constructs a new DeviceRequestScreenRecordingRequest.
             * @param [properties] Properties to set
             */
            constructor(properties?: muster.v1.IDeviceRequestScreenRecordingRequest);

            /**
             * Creates a new DeviceRequestScreenRecordingRequest instance using the specified properties.
             * @param [properties] Properties to set
             * @returns DeviceRequestScreenRecordingRequest instance
             */
            public static create(properties?: muster.v1.IDeviceRequestScreenRecordingRequest): muster.v1.DeviceRequestScreenRecordingRequest;

            /**
             * Encodes the specified DeviceRequestScreenRecordingRequest message. Does not implicitly {@link muster.v1.DeviceRequestScreenRecordingRequest.verify|verify} messages.
             * @param message DeviceRequestScreenRecordingRequest message or plain object to encode
             * @param [writer] Writer to encode to
             * @returns Writer
             */
            public static encode(message: muster.v1.IDeviceRequestScreenRecordingRequest, writer?: $protobuf.Writer): $protobuf.Writer;

            /**
             * Decodes a DeviceRequestScreenRecordingRequest message from the specified reader or buffer.
             * @param reader Reader or buffer to decode from
             * @param [length] Message length if known beforehand
             * @returns DeviceRequestScreenRecordingRequest
             * @throws {Error} If the payload is not a reader or valid buffer
             * @throws {$protobuf.util.ProtocolError} If required fields are missing
             */
            public static decode(reader: ($protobuf.Reader|Uint8Array), length?: number): muster.v1.DeviceRequestScreenRecordingRequest;

            /**
             * Gets the default type url for DeviceRequestScreenRecordingRequest
             * @param [typeUrlPrefix] your custom typeUrlPrefix(default "type.googleapis.com")
             * @returns The default type url
             */
            public static getTypeUrl(typeUrlPrefix?: string): string;
        }

        /** Properties of a DeviceDebugRequest. */
        interface IDeviceDebugRequest {

            /** DeviceDebugRequest what */
            what?: (string|null);

            /** DeviceDebugRequest arg */
            arg?: (string|null);
        }

        /** Represents a DeviceDebugRequest. */
        class DeviceDebugRequest implements IDeviceDebugRequest {

            /**
             * Constructs a new DeviceDebugRequest.
             * @param [properties] Properties to set
             */
            constructor(properties?: muster.v1.IDeviceDebugRequest);

            /** DeviceDebugRequest what. */
            public what: string;

            /** DeviceDebugRequest arg. */
            public arg: string;

            /**
             * Creates a new DeviceDebugRequest instance using the specified properties.
             * @param [properties] Properties to set
             * @returns DeviceDebugRequest instance
             */
            public static create(properties?: muster.v1.IDeviceDebugRequest): muster.v1.DeviceDebugRequest;

            /**
             * Encodes the specified DeviceDebugRequest message. Does not implicitly {@link muster.v1.DeviceDebugRequest.verify|verify} messages.
             * @param message DeviceDebugRequest message or plain object to encode
             * @param [writer] Writer to encode to
             * @returns Writer
             */
            public static encode(message: muster.v1.IDeviceDebugRequest, writer?: $protobuf.Writer): $protobuf.Writer;

            /**
             * Decodes a DeviceDebugRequest message from the specified reader or buffer.
             * @param reader Reader or buffer to decode from
             * @param [length] Message length if known beforehand
             * @returns DeviceDebugRequest
             * @throws {Error} If the payload is not a reader or valid buffer
             * @throws {$protobuf.util.ProtocolError} If required fields are missing
             */
            public static decode(reader: ($protobuf.Reader|Uint8Array), length?: number): muster.v1.DeviceDebugRequest;

            /**
             * Gets the default type url for DeviceDebugRequest
             * @param [typeUrlPrefix] your custom typeUrlPrefix(default "type.googleapis.com")
             * @returns The default type url
             */
            public static getTypeUrl(typeUrlPrefix?: string): string;
        }

        /** Properties of a DebugText. */
        interface IDebugText {

            /** DebugText text */
            text?: (string|null);
        }

        /** Represents a DebugText. */
        class DebugText implements IDebugText {

            /**
             * Constructs a new DebugText.
             * @param [properties] Properties to set
             */
            constructor(properties?: muster.v1.IDebugText);

            /** DebugText text. */
            public text: string;

            /**
             * Creates a new DebugText instance using the specified properties.
             * @param [properties] Properties to set
             * @returns DebugText instance
             */
            public static create(properties?: muster.v1.IDebugText): muster.v1.DebugText;

            /**
             * Encodes the specified DebugText message. Does not implicitly {@link muster.v1.DebugText.verify|verify} messages.
             * @param message DebugText message or plain object to encode
             * @param [writer] Writer to encode to
             * @returns Writer
             */
            public static encode(message: muster.v1.IDebugText, writer?: $protobuf.Writer): $protobuf.Writer;

            /**
             * Decodes a DebugText message from the specified reader or buffer.
             * @param reader Reader or buffer to decode from
             * @param [length] Message length if known beforehand
             * @returns DebugText
             * @throws {Error} If the payload is not a reader or valid buffer
             * @throws {$protobuf.util.ProtocolError} If required fields are missing
             */
            public static decode(reader: ($protobuf.Reader|Uint8Array), length?: number): muster.v1.DebugText;

            /**
             * Gets the default type url for DebugText
             * @param [typeUrlPrefix] your custom typeUrlPrefix(default "type.googleapis.com")
             * @returns The default type url
             */
            public static getTypeUrl(typeUrlPrefix?: string): string;
        }

        /** Properties of a DeviceSetRelayRequest. */
        interface IDeviceSetRelayRequest {

            /** DeviceSetRelayRequest relay */
            relay?: (string|null);
        }

        /** Represents a DeviceSetRelayRequest. */
        class DeviceSetRelayRequest implements IDeviceSetRelayRequest {

            /**
             * Constructs a new DeviceSetRelayRequest.
             * @param [properties] Properties to set
             */
            constructor(properties?: muster.v1.IDeviceSetRelayRequest);

            /** DeviceSetRelayRequest relay. */
            public relay: string;

            /**
             * Creates a new DeviceSetRelayRequest instance using the specified properties.
             * @param [properties] Properties to set
             * @returns DeviceSetRelayRequest instance
             */
            public static create(properties?: muster.v1.IDeviceSetRelayRequest): muster.v1.DeviceSetRelayRequest;

            /**
             * Encodes the specified DeviceSetRelayRequest message. Does not implicitly {@link muster.v1.DeviceSetRelayRequest.verify|verify} messages.
             * @param message DeviceSetRelayRequest message or plain object to encode
             * @param [writer] Writer to encode to
             * @returns Writer
             */
            public static encode(message: muster.v1.IDeviceSetRelayRequest, writer?: $protobuf.Writer): $protobuf.Writer;

            /**
             * Decodes a DeviceSetRelayRequest message from the specified reader or buffer.
             * @param reader Reader or buffer to decode from
             * @param [length] Message length if known beforehand
             * @returns DeviceSetRelayRequest
             * @throws {Error} If the payload is not a reader or valid buffer
             * @throws {$protobuf.util.ProtocolError} If required fields are missing
             */
            public static decode(reader: ($protobuf.Reader|Uint8Array), length?: number): muster.v1.DeviceSetRelayRequest;

            /**
             * Gets the default type url for DeviceSetRelayRequest
             * @param [typeUrlPrefix] your custom typeUrlPrefix(default "type.googleapis.com")
             * @returns The default type url
             */
            public static getTypeUrl(typeUrlPrefix?: string): string;
        }

        /** Properties of a DeviceState. */
        interface IDeviceState {

            /** DeviceState locked */
            locked?: (boolean|null);

            /** DeviceState onConsole */
            onConsole?: (boolean|null);

            /** DeviceState vip */
            vip?: (string|null);

            /** DeviceState vnetUp */
            vnetUp?: (boolean|null);

            /** DeviceState relay */
            relay?: (string|null);

            /** DeviceState uptimeSecs */
            uptimeSecs?: (number|Long|null);

            /** DeviceState accessibility */
            accessibility?: (string|null);

            /** DeviceState covered */
            covered?: (boolean|null);

            /** DeviceState iterm2Automation */
            iterm2Automation?: (string|null);

            /** DeviceState iterm2ApiAvailable */
            iterm2ApiAvailable?: (boolean|null);

            /** DeviceState lockedUseSetup */
            lockedUseSetup?: (string|null);

            /** DeviceState terminalSource */
            terminalSource?: (string|null);

            /** DeviceState manualLockedUseOwner */
            manualLockedUseOwner?: (string|null);

            /** DeviceState manualLockedUseNonce */
            manualLockedUseNonce?: (Uint8Array|null);

            /** DeviceState manualLockedUseActive */
            manualLockedUseActive?: (boolean|null);

            /** DeviceState ghosttyAutomation */
            ghosttyAutomation?: (string|null);

            /** DeviceState screenRecording */
            screenRecording?: (string|null);

            /** DeviceState canRetryVnet */
            canRetryVnet?: (boolean|null);

            /** DeviceState desktopHostAvailable */
            desktopHostAvailable?: (boolean|null);

            /** DeviceState desktopViewerAvailable */
            desktopViewerAvailable?: (boolean|null);

            /** DeviceState blackout */
            blackout?: (muster.v1.IDisplayBlackout|null);
        }

        /** Represents a DeviceState. */
        class DeviceState implements IDeviceState {

            /**
             * Constructs a new DeviceState.
             * @param [properties] Properties to set
             */
            constructor(properties?: muster.v1.IDeviceState);

            /** DeviceState locked. */
            public locked: boolean;

            /** DeviceState onConsole. */
            public onConsole: boolean;

            /** DeviceState vip. */
            public vip: string;

            /** DeviceState vnetUp. */
            public vnetUp: boolean;

            /** DeviceState relay. */
            public relay: string;

            /** DeviceState uptimeSecs. */
            public uptimeSecs: (number|Long);

            /** DeviceState accessibility. */
            public accessibility: string;

            /** DeviceState covered. */
            public covered: boolean;

            /** DeviceState iterm2Automation. */
            public iterm2Automation: string;

            /** DeviceState iterm2ApiAvailable. */
            public iterm2ApiAvailable: boolean;

            /** DeviceState lockedUseSetup. */
            public lockedUseSetup: string;

            /** DeviceState terminalSource. */
            public terminalSource: string;

            /** DeviceState manualLockedUseOwner. */
            public manualLockedUseOwner: string;

            /** DeviceState manualLockedUseNonce. */
            public manualLockedUseNonce: Uint8Array;

            /** DeviceState manualLockedUseActive. */
            public manualLockedUseActive: boolean;

            /** DeviceState ghosttyAutomation. */
            public ghosttyAutomation: string;

            /** DeviceState screenRecording. */
            public screenRecording: string;

            /** DeviceState canRetryVnet. */
            public canRetryVnet: boolean;

            /** DeviceState desktopHostAvailable. */
            public desktopHostAvailable: boolean;

            /** DeviceState desktopViewerAvailable. */
            public desktopViewerAvailable: boolean;

            /** DeviceState blackout. */
            public blackout?: (muster.v1.IDisplayBlackout|null);

            /**
             * Creates a new DeviceState instance using the specified properties.
             * @param [properties] Properties to set
             * @returns DeviceState instance
             */
            public static create(properties?: muster.v1.IDeviceState): muster.v1.DeviceState;

            /**
             * Encodes the specified DeviceState message. Does not implicitly {@link muster.v1.DeviceState.verify|verify} messages.
             * @param message DeviceState message or plain object to encode
             * @param [writer] Writer to encode to
             * @returns Writer
             */
            public static encode(message: muster.v1.IDeviceState, writer?: $protobuf.Writer): $protobuf.Writer;

            /**
             * Decodes a DeviceState message from the specified reader or buffer.
             * @param reader Reader or buffer to decode from
             * @param [length] Message length if known beforehand
             * @returns DeviceState
             * @throws {Error} If the payload is not a reader or valid buffer
             * @throws {$protobuf.util.ProtocolError} If required fields are missing
             */
            public static decode(reader: ($protobuf.Reader|Uint8Array), length?: number): muster.v1.DeviceState;

            /**
             * Gets the default type url for DeviceState
             * @param [typeUrlPrefix] your custom typeUrlPrefix(default "type.googleapis.com")
             * @returns The default type url
             */
            public static getTypeUrl(typeUrlPrefix?: string): string;
        }

        /** Properties of a DisplayBlackout. */
        interface IDisplayBlackout {

            /** DisplayBlackout enabled */
            enabled?: (boolean|null);

            /** DisplayBlackout status */
            status?: (string|null);
        }

        /** Represents a DisplayBlackout. */
        class DisplayBlackout implements IDisplayBlackout {

            /**
             * Constructs a new DisplayBlackout.
             * @param [properties] Properties to set
             */
            constructor(properties?: muster.v1.IDisplayBlackout);

            /** DisplayBlackout enabled. */
            public enabled: boolean;

            /** DisplayBlackout status. */
            public status: string;

            /**
             * Creates a new DisplayBlackout instance using the specified properties.
             * @param [properties] Properties to set
             * @returns DisplayBlackout instance
             */
            public static create(properties?: muster.v1.IDisplayBlackout): muster.v1.DisplayBlackout;

            /**
             * Encodes the specified DisplayBlackout message. Does not implicitly {@link muster.v1.DisplayBlackout.verify|verify} messages.
             * @param message DisplayBlackout message or plain object to encode
             * @param [writer] Writer to encode to
             * @returns Writer
             */
            public static encode(message: muster.v1.IDisplayBlackout, writer?: $protobuf.Writer): $protobuf.Writer;

            /**
             * Decodes a DisplayBlackout message from the specified reader or buffer.
             * @param reader Reader or buffer to decode from
             * @param [length] Message length if known beforehand
             * @returns DisplayBlackout
             * @throws {Error} If the payload is not a reader or valid buffer
             * @throws {$protobuf.util.ProtocolError} If required fields are missing
             */
            public static decode(reader: ($protobuf.Reader|Uint8Array), length?: number): muster.v1.DisplayBlackout;

            /**
             * Gets the default type url for DisplayBlackout
             * @param [typeUrlPrefix] your custom typeUrlPrefix(default "type.googleapis.com")
             * @returns The default type url
             */
            public static getTypeUrl(typeUrlPrefix?: string): string;
        }

        /** Properties of a DeviceSetCoverRequest. */
        interface IDeviceSetCoverRequest {

            /** DeviceSetCoverRequest on */
            on?: (boolean|null);
        }

        /** Represents a DeviceSetCoverRequest. */
        class DeviceSetCoverRequest implements IDeviceSetCoverRequest {

            /**
             * Constructs a new DeviceSetCoverRequest.
             * @param [properties] Properties to set
             */
            constructor(properties?: muster.v1.IDeviceSetCoverRequest);

            /** DeviceSetCoverRequest on. */
            public on: boolean;

            /**
             * Creates a new DeviceSetCoverRequest instance using the specified properties.
             * @param [properties] Properties to set
             * @returns DeviceSetCoverRequest instance
             */
            public static create(properties?: muster.v1.IDeviceSetCoverRequest): muster.v1.DeviceSetCoverRequest;

            /**
             * Encodes the specified DeviceSetCoverRequest message. Does not implicitly {@link muster.v1.DeviceSetCoverRequest.verify|verify} messages.
             * @param message DeviceSetCoverRequest message or plain object to encode
             * @param [writer] Writer to encode to
             * @returns Writer
             */
            public static encode(message: muster.v1.IDeviceSetCoverRequest, writer?: $protobuf.Writer): $protobuf.Writer;

            /**
             * Decodes a DeviceSetCoverRequest message from the specified reader or buffer.
             * @param reader Reader or buffer to decode from
             * @param [length] Message length if known beforehand
             * @returns DeviceSetCoverRequest
             * @throws {Error} If the payload is not a reader or valid buffer
             * @throws {$protobuf.util.ProtocolError} If required fields are missing
             */
            public static decode(reader: ($protobuf.Reader|Uint8Array), length?: number): muster.v1.DeviceSetCoverRequest;

            /**
             * Gets the default type url for DeviceSetCoverRequest
             * @param [typeUrlPrefix] your custom typeUrlPrefix(default "type.googleapis.com")
             * @returns The default type url
             */
            public static getTypeUrl(typeUrlPrefix?: string): string;
        }

        /** Properties of a LockedUseOperation. */
        interface ILockedUseOperation {

            /** LockedUseOperation send */
            send?: (muster.v1.IAgentSendRequest|null);

            /** LockedUseOperation respond */
            respond?: (muster.v1.IAgentRespondRequest|null);

            /** LockedUseOperation interrupt */
            interrupt?: (muster.v1.IAgentInterruptRequest|null);

            /** LockedUseOperation inspect */
            inspect?: (muster.v1.IAgentInspectRequest|null);

            /** LockedUseOperation terminal */
            terminal?: (muster.v1.ITerminalLeaseRequest|null);

            /** LockedUseOperation chatLoad */
            chatLoad?: (muster.v1.IAgentChatsRequest|null);

            /** LockedUseOperation chatOpen */
            chatOpen?: (muster.v1.IAgentChatOpenRequest|null);

            /** LockedUseOperation chatOptions */
            chatOptions?: (muster.v1.IAgentChatOptionsRequest|null);

            /** LockedUseOperation chatSetOptions */
            chatSetOptions?: (muster.v1.IAgentChatSetOptionsRequest|null);

            /** LockedUseOperation device */
            device?: (muster.v1.IDeviceLeaseRequest|null);

            /** LockedUseOperation complete */
            complete?: (muster.v1.IAgentCompleteRequest|null);

            /** LockedUseOperation terminalCreate */
            terminalCreate?: (muster.v1.ITerminalCreateRequest|null);

            /** LockedUseOperation organize */
            organize?: (muster.v1.IAgentOrganizeRequest|null);

            /** LockedUseOperation nativeCreate */
            nativeCreate?: (muster.v1.IAgentNativeCreateRequest|null);

            /** LockedUseOperation providerQueue */
            providerQueue?: (string|null);
        }

        /** Represents a LockedUseOperation. */
        class LockedUseOperation implements ILockedUseOperation {

            /**
             * Constructs a new LockedUseOperation.
             * @param [properties] Properties to set
             */
            constructor(properties?: muster.v1.ILockedUseOperation);

            /** LockedUseOperation send. */
            public send?: (muster.v1.IAgentSendRequest|null);

            /** LockedUseOperation respond. */
            public respond?: (muster.v1.IAgentRespondRequest|null);

            /** LockedUseOperation interrupt. */
            public interrupt?: (muster.v1.IAgentInterruptRequest|null);

            /** LockedUseOperation inspect. */
            public inspect?: (muster.v1.IAgentInspectRequest|null);

            /** LockedUseOperation terminal. */
            public terminal?: (muster.v1.ITerminalLeaseRequest|null);

            /** LockedUseOperation chatLoad. */
            public chatLoad?: (muster.v1.IAgentChatsRequest|null);

            /** LockedUseOperation chatOpen. */
            public chatOpen?: (muster.v1.IAgentChatOpenRequest|null);

            /** LockedUseOperation chatOptions. */
            public chatOptions?: (muster.v1.IAgentChatOptionsRequest|null);

            /** LockedUseOperation chatSetOptions. */
            public chatSetOptions?: (muster.v1.IAgentChatSetOptionsRequest|null);

            /** LockedUseOperation device. */
            public device?: (muster.v1.IDeviceLeaseRequest|null);

            /** LockedUseOperation complete. */
            public complete?: (muster.v1.IAgentCompleteRequest|null);

            /** LockedUseOperation terminalCreate. */
            public terminalCreate?: (muster.v1.ITerminalCreateRequest|null);

            /** LockedUseOperation organize. */
            public organize?: (muster.v1.IAgentOrganizeRequest|null);

            /** LockedUseOperation nativeCreate. */
            public nativeCreate?: (muster.v1.IAgentNativeCreateRequest|null);

            /** LockedUseOperation providerQueue. */
            public providerQueue: string;

            /** LockedUseOperation operation. */
            public operation?: ("send"|"respond"|"interrupt"|"inspect"|"terminal"|"chatLoad"|"chatOpen"|"chatOptions"|"chatSetOptions"|"device"|"complete"|"terminalCreate"|"organize"|"nativeCreate");

            /**
             * Creates a new LockedUseOperation instance using the specified properties.
             * @param [properties] Properties to set
             * @returns LockedUseOperation instance
             */
            public static create(properties?: muster.v1.ILockedUseOperation): muster.v1.LockedUseOperation;

            /**
             * Encodes the specified LockedUseOperation message. Does not implicitly {@link muster.v1.LockedUseOperation.verify|verify} messages.
             * @param message LockedUseOperation message or plain object to encode
             * @param [writer] Writer to encode to
             * @returns Writer
             */
            public static encode(message: muster.v1.ILockedUseOperation, writer?: $protobuf.Writer): $protobuf.Writer;

            /**
             * Decodes a LockedUseOperation message from the specified reader or buffer.
             * @param reader Reader or buffer to decode from
             * @param [length] Message length if known beforehand
             * @returns LockedUseOperation
             * @throws {Error} If the payload is not a reader or valid buffer
             * @throws {$protobuf.util.ProtocolError} If required fields are missing
             */
            public static decode(reader: ($protobuf.Reader|Uint8Array), length?: number): muster.v1.LockedUseOperation;

            /**
             * Gets the default type url for LockedUseOperation
             * @param [typeUrlPrefix] your custom typeUrlPrefix(default "type.googleapis.com")
             * @returns The default type url
             */
            public static getTypeUrl(typeUrlPrefix?: string): string;
        }

        /** Properties of an AgentInspectRequest. */
        interface IAgentInspectRequest {

            /** AgentInspectRequest session */
            session?: (string|null);

            /** AgentInspectRequest opId */
            opId?: (string|null);
        }

        /** Represents an AgentInspectRequest. */
        class AgentInspectRequest implements IAgentInspectRequest {

            /**
             * Constructs a new AgentInspectRequest.
             * @param [properties] Properties to set
             */
            constructor(properties?: muster.v1.IAgentInspectRequest);

            /** AgentInspectRequest session. */
            public session: string;

            /** AgentInspectRequest opId. */
            public opId: string;

            /**
             * Creates a new AgentInspectRequest instance using the specified properties.
             * @param [properties] Properties to set
             * @returns AgentInspectRequest instance
             */
            public static create(properties?: muster.v1.IAgentInspectRequest): muster.v1.AgentInspectRequest;

            /**
             * Encodes the specified AgentInspectRequest message. Does not implicitly {@link muster.v1.AgentInspectRequest.verify|verify} messages.
             * @param message AgentInspectRequest message or plain object to encode
             * @param [writer] Writer to encode to
             * @returns Writer
             */
            public static encode(message: muster.v1.IAgentInspectRequest, writer?: $protobuf.Writer): $protobuf.Writer;

            /**
             * Decodes an AgentInspectRequest message from the specified reader or buffer.
             * @param reader Reader or buffer to decode from
             * @param [length] Message length if known beforehand
             * @returns AgentInspectRequest
             * @throws {Error} If the payload is not a reader or valid buffer
             * @throws {$protobuf.util.ProtocolError} If required fields are missing
             */
            public static decode(reader: ($protobuf.Reader|Uint8Array), length?: number): muster.v1.AgentInspectRequest;

            /**
             * Gets the default type url for AgentInspectRequest
             * @param [typeUrlPrefix] your custom typeUrlPrefix(default "type.googleapis.com")
             * @returns The default type url
             */
            public static getTypeUrl(typeUrlPrefix?: string): string;
        }

        /** Properties of an AgentSideQuestionRequest. */
        interface IAgentSideQuestionRequest {

            /** AgentSideQuestionRequest session */
            session?: (string|null);

            /** AgentSideQuestionRequest question */
            question?: (string|null);

            /** AgentSideQuestionRequest action */
            action?: (muster.v1.AgentSideQuestionRequest.Action|null);

            /** AgentSideQuestionRequest opId */
            opId?: (string|null);
        }

        /** Represents an AgentSideQuestionRequest. */
        class AgentSideQuestionRequest implements IAgentSideQuestionRequest {

            /**
             * Constructs a new AgentSideQuestionRequest.
             * @param [properties] Properties to set
             */
            constructor(properties?: muster.v1.IAgentSideQuestionRequest);

            /** AgentSideQuestionRequest session. */
            public session: string;

            /** AgentSideQuestionRequest question. */
            public question: string;

            /** AgentSideQuestionRequest action. */
            public action: muster.v1.AgentSideQuestionRequest.Action;

            /** AgentSideQuestionRequest opId. */
            public opId: string;

            /**
             * Creates a new AgentSideQuestionRequest instance using the specified properties.
             * @param [properties] Properties to set
             * @returns AgentSideQuestionRequest instance
             */
            public static create(properties?: muster.v1.IAgentSideQuestionRequest): muster.v1.AgentSideQuestionRequest;

            /**
             * Encodes the specified AgentSideQuestionRequest message. Does not implicitly {@link muster.v1.AgentSideQuestionRequest.verify|verify} messages.
             * @param message AgentSideQuestionRequest message or plain object to encode
             * @param [writer] Writer to encode to
             * @returns Writer
             */
            public static encode(message: muster.v1.IAgentSideQuestionRequest, writer?: $protobuf.Writer): $protobuf.Writer;

            /**
             * Decodes an AgentSideQuestionRequest message from the specified reader or buffer.
             * @param reader Reader or buffer to decode from
             * @param [length] Message length if known beforehand
             * @returns AgentSideQuestionRequest
             * @throws {Error} If the payload is not a reader or valid buffer
             * @throws {$protobuf.util.ProtocolError} If required fields are missing
             */
            public static decode(reader: ($protobuf.Reader|Uint8Array), length?: number): muster.v1.AgentSideQuestionRequest;

            /**
             * Gets the default type url for AgentSideQuestionRequest
             * @param [typeUrlPrefix] your custom typeUrlPrefix(default "type.googleapis.com")
             * @returns The default type url
             */
            public static getTypeUrl(typeUrlPrefix?: string): string;
        }

        namespace AgentSideQuestionRequest {

            /** Action enum. */
            enum Action {
                CREATE = 0,
                ASK = 1,
                END = 2
            }
        }

        /** Properties of an AgentSideAnswer. */
        interface IAgentSideAnswer {

            /** AgentSideAnswer session */
            session?: (muster.v1.IAgentSession|null);
        }

        /** Represents an AgentSideAnswer. */
        class AgentSideAnswer implements IAgentSideAnswer {

            /**
             * Constructs a new AgentSideAnswer.
             * @param [properties] Properties to set
             */
            constructor(properties?: muster.v1.IAgentSideAnswer);

            /** AgentSideAnswer session. */
            public session?: (muster.v1.IAgentSession|null);

            /**
             * Creates a new AgentSideAnswer instance using the specified properties.
             * @param [properties] Properties to set
             * @returns AgentSideAnswer instance
             */
            public static create(properties?: muster.v1.IAgentSideAnswer): muster.v1.AgentSideAnswer;

            /**
             * Encodes the specified AgentSideAnswer message. Does not implicitly {@link muster.v1.AgentSideAnswer.verify|verify} messages.
             * @param message AgentSideAnswer message or plain object to encode
             * @param [writer] Writer to encode to
             * @returns Writer
             */
            public static encode(message: muster.v1.IAgentSideAnswer, writer?: $protobuf.Writer): $protobuf.Writer;

            /**
             * Decodes an AgentSideAnswer message from the specified reader or buffer.
             * @param reader Reader or buffer to decode from
             * @param [length] Message length if known beforehand
             * @returns AgentSideAnswer
             * @throws {Error} If the payload is not a reader or valid buffer
             * @throws {$protobuf.util.ProtocolError} If required fields are missing
             */
            public static decode(reader: ($protobuf.Reader|Uint8Array), length?: number): muster.v1.AgentSideAnswer;

            /**
             * Gets the default type url for AgentSideAnswer
             * @param [typeUrlPrefix] your custom typeUrlPrefix(default "type.googleapis.com")
             * @returns The default type url
             */
            public static getTypeUrl(typeUrlPrefix?: string): string;
        }

        /** Properties of an AgentCompleteRequest. */
        interface IAgentCompleteRequest {

            /** AgentCompleteRequest session */
            session?: (string|null);

            /** AgentCompleteRequest opId */
            opId?: (string|null);
        }

        /** Represents an AgentCompleteRequest. */
        class AgentCompleteRequest implements IAgentCompleteRequest {

            /**
             * Constructs a new AgentCompleteRequest.
             * @param [properties] Properties to set
             */
            constructor(properties?: muster.v1.IAgentCompleteRequest);

            /** AgentCompleteRequest session. */
            public session: string;

            /** AgentCompleteRequest opId. */
            public opId: string;

            /**
             * Creates a new AgentCompleteRequest instance using the specified properties.
             * @param [properties] Properties to set
             * @returns AgentCompleteRequest instance
             */
            public static create(properties?: muster.v1.IAgentCompleteRequest): muster.v1.AgentCompleteRequest;

            /**
             * Encodes the specified AgentCompleteRequest message. Does not implicitly {@link muster.v1.AgentCompleteRequest.verify|verify} messages.
             * @param message AgentCompleteRequest message or plain object to encode
             * @param [writer] Writer to encode to
             * @returns Writer
             */
            public static encode(message: muster.v1.IAgentCompleteRequest, writer?: $protobuf.Writer): $protobuf.Writer;

            /**
             * Decodes an AgentCompleteRequest message from the specified reader or buffer.
             * @param reader Reader or buffer to decode from
             * @param [length] Message length if known beforehand
             * @returns AgentCompleteRequest
             * @throws {Error} If the payload is not a reader or valid buffer
             * @throws {$protobuf.util.ProtocolError} If required fields are missing
             */
            public static decode(reader: ($protobuf.Reader|Uint8Array), length?: number): muster.v1.AgentCompleteRequest;

            /**
             * Gets the default type url for AgentCompleteRequest
             * @param [typeUrlPrefix] your custom typeUrlPrefix(default "type.googleapis.com")
             * @returns The default type url
             */
            public static getTypeUrl(typeUrlPrefix?: string): string;
        }

        /** Properties of an AgentCompletion. */
        interface IAgentCompletion {

            /** AgentCompletion session */
            session?: (string|null);

            /** AgentCompletion text */
            text?: (string|null);
        }

        /** Represents an AgentCompletion. */
        class AgentCompletion implements IAgentCompletion {

            /**
             * Constructs a new AgentCompletion.
             * @param [properties] Properties to set
             */
            constructor(properties?: muster.v1.IAgentCompletion);

            /** AgentCompletion session. */
            public session: string;

            /** AgentCompletion text. */
            public text: string;

            /**
             * Creates a new AgentCompletion instance using the specified properties.
             * @param [properties] Properties to set
             * @returns AgentCompletion instance
             */
            public static create(properties?: muster.v1.IAgentCompletion): muster.v1.AgentCompletion;

            /**
             * Encodes the specified AgentCompletion message. Does not implicitly {@link muster.v1.AgentCompletion.verify|verify} messages.
             * @param message AgentCompletion message or plain object to encode
             * @param [writer] Writer to encode to
             * @returns Writer
             */
            public static encode(message: muster.v1.IAgentCompletion, writer?: $protobuf.Writer): $protobuf.Writer;

            /**
             * Decodes an AgentCompletion message from the specified reader or buffer.
             * @param reader Reader or buffer to decode from
             * @param [length] Message length if known beforehand
             * @returns AgentCompletion
             * @throws {Error} If the payload is not a reader or valid buffer
             * @throws {$protobuf.util.ProtocolError} If required fields are missing
             */
            public static decode(reader: ($protobuf.Reader|Uint8Array), length?: number): muster.v1.AgentCompletion;

            /**
             * Gets the default type url for AgentCompletion
             * @param [typeUrlPrefix] your custom typeUrlPrefix(default "type.googleapis.com")
             * @returns The default type url
             */
            public static getTypeUrl(typeUrlPrefix?: string): string;
        }

        /** Properties of a DiagnosticsUploadRequest. */
        interface IDiagnosticsUploadRequest {

            /** DiagnosticsUploadRequest kind */
            kind?: (string|null);

            /** DiagnosticsUploadRequest data */
            data?: (Uint8Array|null);
        }

        /** Represents a DiagnosticsUploadRequest. */
        class DiagnosticsUploadRequest implements IDiagnosticsUploadRequest {

            /**
             * Constructs a new DiagnosticsUploadRequest.
             * @param [properties] Properties to set
             */
            constructor(properties?: muster.v1.IDiagnosticsUploadRequest);

            /** DiagnosticsUploadRequest kind. */
            public kind: string;

            /** DiagnosticsUploadRequest data. */
            public data: Uint8Array;

            /**
             * Creates a new DiagnosticsUploadRequest instance using the specified properties.
             * @param [properties] Properties to set
             * @returns DiagnosticsUploadRequest instance
             */
            public static create(properties?: muster.v1.IDiagnosticsUploadRequest): muster.v1.DiagnosticsUploadRequest;

            /**
             * Encodes the specified DiagnosticsUploadRequest message. Does not implicitly {@link muster.v1.DiagnosticsUploadRequest.verify|verify} messages.
             * @param message DiagnosticsUploadRequest message or plain object to encode
             * @param [writer] Writer to encode to
             * @returns Writer
             */
            public static encode(message: muster.v1.IDiagnosticsUploadRequest, writer?: $protobuf.Writer): $protobuf.Writer;

            /**
             * Decodes a DiagnosticsUploadRequest message from the specified reader or buffer.
             * @param reader Reader or buffer to decode from
             * @param [length] Message length if known beforehand
             * @returns DiagnosticsUploadRequest
             * @throws {Error} If the payload is not a reader or valid buffer
             * @throws {$protobuf.util.ProtocolError} If required fields are missing
             */
            public static decode(reader: ($protobuf.Reader|Uint8Array), length?: number): muster.v1.DiagnosticsUploadRequest;

            /**
             * Gets the default type url for DiagnosticsUploadRequest
             * @param [typeUrlPrefix] your custom typeUrlPrefix(default "type.googleapis.com")
             * @returns The default type url
             */
            public static getTypeUrl(typeUrlPrefix?: string): string;
        }

        /** Properties of a DiagnosticsSaved. */
        interface IDiagnosticsSaved {

            /** DiagnosticsSaved path */
            path?: (string|null);
        }

        /** Represents a DiagnosticsSaved. */
        class DiagnosticsSaved implements IDiagnosticsSaved {

            /**
             * Constructs a new DiagnosticsSaved.
             * @param [properties] Properties to set
             */
            constructor(properties?: muster.v1.IDiagnosticsSaved);

            /** DiagnosticsSaved path. */
            public path: string;

            /**
             * Creates a new DiagnosticsSaved instance using the specified properties.
             * @param [properties] Properties to set
             * @returns DiagnosticsSaved instance
             */
            public static create(properties?: muster.v1.IDiagnosticsSaved): muster.v1.DiagnosticsSaved;

            /**
             * Encodes the specified DiagnosticsSaved message. Does not implicitly {@link muster.v1.DiagnosticsSaved.verify|verify} messages.
             * @param message DiagnosticsSaved message or plain object to encode
             * @param [writer] Writer to encode to
             * @returns Writer
             */
            public static encode(message: muster.v1.IDiagnosticsSaved, writer?: $protobuf.Writer): $protobuf.Writer;

            /**
             * Decodes a DiagnosticsSaved message from the specified reader or buffer.
             * @param reader Reader or buffer to decode from
             * @param [length] Message length if known beforehand
             * @returns DiagnosticsSaved
             * @throws {Error} If the payload is not a reader or valid buffer
             * @throws {$protobuf.util.ProtocolError} If required fields are missing
             */
            public static decode(reader: ($protobuf.Reader|Uint8Array), length?: number): muster.v1.DiagnosticsSaved;

            /**
             * Gets the default type url for DiagnosticsSaved
             * @param [typeUrlPrefix] your custom typeUrlPrefix(default "type.googleapis.com")
             * @returns The default type url
             */
            public static getTypeUrl(typeUrlPrefix?: string): string;
        }

        /** Properties of a TerminalLeaseRequest. */
        interface ITerminalLeaseRequest {

            /** TerminalLeaseRequest opId */
            opId?: (string|null);

            /** TerminalLeaseRequest session */
            session?: (string|null);
        }

        /** Represents a TerminalLeaseRequest. */
        class TerminalLeaseRequest implements ITerminalLeaseRequest {

            /**
             * Constructs a new TerminalLeaseRequest.
             * @param [properties] Properties to set
             */
            constructor(properties?: muster.v1.ITerminalLeaseRequest);

            /** TerminalLeaseRequest opId. */
            public opId: string;

            /** TerminalLeaseRequest session. */
            public session: string;

            /**
             * Creates a new TerminalLeaseRequest instance using the specified properties.
             * @param [properties] Properties to set
             * @returns TerminalLeaseRequest instance
             */
            public static create(properties?: muster.v1.ITerminalLeaseRequest): muster.v1.TerminalLeaseRequest;

            /**
             * Encodes the specified TerminalLeaseRequest message. Does not implicitly {@link muster.v1.TerminalLeaseRequest.verify|verify} messages.
             * @param message TerminalLeaseRequest message or plain object to encode
             * @param [writer] Writer to encode to
             * @returns Writer
             */
            public static encode(message: muster.v1.ITerminalLeaseRequest, writer?: $protobuf.Writer): $protobuf.Writer;

            /**
             * Decodes a TerminalLeaseRequest message from the specified reader or buffer.
             * @param reader Reader or buffer to decode from
             * @param [length] Message length if known beforehand
             * @returns TerminalLeaseRequest
             * @throws {Error} If the payload is not a reader or valid buffer
             * @throws {$protobuf.util.ProtocolError} If required fields are missing
             */
            public static decode(reader: ($protobuf.Reader|Uint8Array), length?: number): muster.v1.TerminalLeaseRequest;

            /**
             * Gets the default type url for TerminalLeaseRequest
             * @param [typeUrlPrefix] your custom typeUrlPrefix(default "type.googleapis.com")
             * @returns The default type url
             */
            public static getTypeUrl(typeUrlPrefix?: string): string;
        }

        /** Properties of a DeviceLeaseRequest. */
        interface IDeviceLeaseRequest {

            /** DeviceLeaseRequest opId */
            opId?: (string|null);
        }

        /** Represents a DeviceLeaseRequest. */
        class DeviceLeaseRequest implements IDeviceLeaseRequest {

            /**
             * Constructs a new DeviceLeaseRequest.
             * @param [properties] Properties to set
             */
            constructor(properties?: muster.v1.IDeviceLeaseRequest);

            /** DeviceLeaseRequest opId. */
            public opId: string;

            /**
             * Creates a new DeviceLeaseRequest instance using the specified properties.
             * @param [properties] Properties to set
             * @returns DeviceLeaseRequest instance
             */
            public static create(properties?: muster.v1.IDeviceLeaseRequest): muster.v1.DeviceLeaseRequest;

            /**
             * Encodes the specified DeviceLeaseRequest message. Does not implicitly {@link muster.v1.DeviceLeaseRequest.verify|verify} messages.
             * @param message DeviceLeaseRequest message or plain object to encode
             * @param [writer] Writer to encode to
             * @returns Writer
             */
            public static encode(message: muster.v1.IDeviceLeaseRequest, writer?: $protobuf.Writer): $protobuf.Writer;

            /**
             * Decodes a DeviceLeaseRequest message from the specified reader or buffer.
             * @param reader Reader or buffer to decode from
             * @param [length] Message length if known beforehand
             * @returns DeviceLeaseRequest
             * @throws {Error} If the payload is not a reader or valid buffer
             * @throws {$protobuf.util.ProtocolError} If required fields are missing
             */
            public static decode(reader: ($protobuf.Reader|Uint8Array), length?: number): muster.v1.DeviceLeaseRequest;

            /**
             * Gets the default type url for DeviceLeaseRequest
             * @param [typeUrlPrefix] your custom typeUrlPrefix(default "type.googleapis.com")
             * @returns The default type url
             */
            public static getTypeUrl(typeUrlPrefix?: string): string;
        }

        /** Properties of a LockedUsePrepareRequest. */
        interface ILockedUsePrepareRequest {

            /** LockedUsePrepareRequest operation */
            operation?: (muster.v1.ILockedUseOperation|null);
        }

        /** Represents a LockedUsePrepareRequest. */
        class LockedUsePrepareRequest implements ILockedUsePrepareRequest {

            /**
             * Constructs a new LockedUsePrepareRequest.
             * @param [properties] Properties to set
             */
            constructor(properties?: muster.v1.ILockedUsePrepareRequest);

            /** LockedUsePrepareRequest operation. */
            public operation?: (muster.v1.ILockedUseOperation|null);

            /**
             * Creates a new LockedUsePrepareRequest instance using the specified properties.
             * @param [properties] Properties to set
             * @returns LockedUsePrepareRequest instance
             */
            public static create(properties?: muster.v1.ILockedUsePrepareRequest): muster.v1.LockedUsePrepareRequest;

            /**
             * Encodes the specified LockedUsePrepareRequest message. Does not implicitly {@link muster.v1.LockedUsePrepareRequest.verify|verify} messages.
             * @param message LockedUsePrepareRequest message or plain object to encode
             * @param [writer] Writer to encode to
             * @returns Writer
             */
            public static encode(message: muster.v1.ILockedUsePrepareRequest, writer?: $protobuf.Writer): $protobuf.Writer;

            /**
             * Decodes a LockedUsePrepareRequest message from the specified reader or buffer.
             * @param reader Reader or buffer to decode from
             * @param [length] Message length if known beforehand
             * @returns LockedUsePrepareRequest
             * @throws {Error} If the payload is not a reader or valid buffer
             * @throws {$protobuf.util.ProtocolError} If required fields are missing
             */
            public static decode(reader: ($protobuf.Reader|Uint8Array), length?: number): muster.v1.LockedUsePrepareRequest;

            /**
             * Gets the default type url for LockedUsePrepareRequest
             * @param [typeUrlPrefix] your custom typeUrlPrefix(default "type.googleapis.com")
             * @returns The default type url
             */
            public static getTypeUrl(typeUrlPrefix?: string): string;
        }

        /** Properties of a LockedUseChallenge. */
        interface ILockedUseChallenge {

            /** LockedUseChallenge challenge */
            challenge?: (Uint8Array|null);
        }

        /** Represents a LockedUseChallenge. */
        class LockedUseChallenge implements ILockedUseChallenge {

            /**
             * Constructs a new LockedUseChallenge.
             * @param [properties] Properties to set
             */
            constructor(properties?: muster.v1.ILockedUseChallenge);

            /** LockedUseChallenge challenge. */
            public challenge: Uint8Array;

            /**
             * Creates a new LockedUseChallenge instance using the specified properties.
             * @param [properties] Properties to set
             * @returns LockedUseChallenge instance
             */
            public static create(properties?: muster.v1.ILockedUseChallenge): muster.v1.LockedUseChallenge;

            /**
             * Encodes the specified LockedUseChallenge message. Does not implicitly {@link muster.v1.LockedUseChallenge.verify|verify} messages.
             * @param message LockedUseChallenge message or plain object to encode
             * @param [writer] Writer to encode to
             * @returns Writer
             */
            public static encode(message: muster.v1.ILockedUseChallenge, writer?: $protobuf.Writer): $protobuf.Writer;

            /**
             * Decodes a LockedUseChallenge message from the specified reader or buffer.
             * @param reader Reader or buffer to decode from
             * @param [length] Message length if known beforehand
             * @returns LockedUseChallenge
             * @throws {Error} If the payload is not a reader or valid buffer
             * @throws {$protobuf.util.ProtocolError} If required fields are missing
             */
            public static decode(reader: ($protobuf.Reader|Uint8Array), length?: number): muster.v1.LockedUseChallenge;

            /**
             * Gets the default type url for LockedUseChallenge
             * @param [typeUrlPrefix] your custom typeUrlPrefix(default "type.googleapis.com")
             * @returns The default type url
             */
            public static getTypeUrl(typeUrlPrefix?: string): string;
        }

        /** Properties of a LockedUseExecuteRequest. */
        interface ILockedUseExecuteRequest {

            /** LockedUseExecuteRequest challenge */
            challenge?: (Uint8Array|null);

            /** LockedUseExecuteRequest signature */
            signature?: (Uint8Array|null);
        }

        /** Represents a LockedUseExecuteRequest. */
        class LockedUseExecuteRequest implements ILockedUseExecuteRequest {

            /**
             * Constructs a new LockedUseExecuteRequest.
             * @param [properties] Properties to set
             */
            constructor(properties?: muster.v1.ILockedUseExecuteRequest);

            /** LockedUseExecuteRequest challenge. */
            public challenge: Uint8Array;

            /** LockedUseExecuteRequest signature. */
            public signature: Uint8Array;

            /**
             * Creates a new LockedUseExecuteRequest instance using the specified properties.
             * @param [properties] Properties to set
             * @returns LockedUseExecuteRequest instance
             */
            public static create(properties?: muster.v1.ILockedUseExecuteRequest): muster.v1.LockedUseExecuteRequest;

            /**
             * Encodes the specified LockedUseExecuteRequest message. Does not implicitly {@link muster.v1.LockedUseExecuteRequest.verify|verify} messages.
             * @param message LockedUseExecuteRequest message or plain object to encode
             * @param [writer] Writer to encode to
             * @returns Writer
             */
            public static encode(message: muster.v1.ILockedUseExecuteRequest, writer?: $protobuf.Writer): $protobuf.Writer;

            /**
             * Decodes a LockedUseExecuteRequest message from the specified reader or buffer.
             * @param reader Reader or buffer to decode from
             * @param [length] Message length if known beforehand
             * @returns LockedUseExecuteRequest
             * @throws {Error} If the payload is not a reader or valid buffer
             * @throws {$protobuf.util.ProtocolError} If required fields are missing
             */
            public static decode(reader: ($protobuf.Reader|Uint8Array), length?: number): muster.v1.LockedUseExecuteRequest;

            /**
             * Gets the default type url for LockedUseExecuteRequest
             * @param [typeUrlPrefix] your custom typeUrlPrefix(default "type.googleapis.com")
             * @returns The default type url
             */
            public static getTypeUrl(typeUrlPrefix?: string): string;
        }

        /** Properties of a LockedUseRenewRequest. */
        interface ILockedUseRenewRequest {

            /** LockedUseRenewRequest nonce */
            nonce?: (Uint8Array|null);
        }

        /** Represents a LockedUseRenewRequest. */
        class LockedUseRenewRequest implements ILockedUseRenewRequest {

            /**
             * Constructs a new LockedUseRenewRequest.
             * @param [properties] Properties to set
             */
            constructor(properties?: muster.v1.ILockedUseRenewRequest);

            /** LockedUseRenewRequest nonce. */
            public nonce: Uint8Array;

            /**
             * Creates a new LockedUseRenewRequest instance using the specified properties.
             * @param [properties] Properties to set
             * @returns LockedUseRenewRequest instance
             */
            public static create(properties?: muster.v1.ILockedUseRenewRequest): muster.v1.LockedUseRenewRequest;

            /**
             * Encodes the specified LockedUseRenewRequest message. Does not implicitly {@link muster.v1.LockedUseRenewRequest.verify|verify} messages.
             * @param message LockedUseRenewRequest message or plain object to encode
             * @param [writer] Writer to encode to
             * @returns Writer
             */
            public static encode(message: muster.v1.ILockedUseRenewRequest, writer?: $protobuf.Writer): $protobuf.Writer;

            /**
             * Decodes a LockedUseRenewRequest message from the specified reader or buffer.
             * @param reader Reader or buffer to decode from
             * @param [length] Message length if known beforehand
             * @returns LockedUseRenewRequest
             * @throws {Error} If the payload is not a reader or valid buffer
             * @throws {$protobuf.util.ProtocolError} If required fields are missing
             */
            public static decode(reader: ($protobuf.Reader|Uint8Array), length?: number): muster.v1.LockedUseRenewRequest;

            /**
             * Gets the default type url for LockedUseRenewRequest
             * @param [typeUrlPrefix] your custom typeUrlPrefix(default "type.googleapis.com")
             * @returns The default type url
             */
            public static getTypeUrl(typeUrlPrefix?: string): string;
        }

        /** Properties of a LockedUseExtendRequest. */
        interface ILockedUseExtendRequest {

            /** LockedUseExtendRequest challenge */
            challenge?: (Uint8Array|null);

            /** LockedUseExtendRequest signature */
            signature?: (Uint8Array|null);
        }

        /** Represents a LockedUseExtendRequest. */
        class LockedUseExtendRequest implements ILockedUseExtendRequest {

            /**
             * Constructs a new LockedUseExtendRequest.
             * @param [properties] Properties to set
             */
            constructor(properties?: muster.v1.ILockedUseExtendRequest);

            /** LockedUseExtendRequest challenge. */
            public challenge: Uint8Array;

            /** LockedUseExtendRequest signature. */
            public signature: Uint8Array;

            /**
             * Creates a new LockedUseExtendRequest instance using the specified properties.
             * @param [properties] Properties to set
             * @returns LockedUseExtendRequest instance
             */
            public static create(properties?: muster.v1.ILockedUseExtendRequest): muster.v1.LockedUseExtendRequest;

            /**
             * Encodes the specified LockedUseExtendRequest message. Does not implicitly {@link muster.v1.LockedUseExtendRequest.verify|verify} messages.
             * @param message LockedUseExtendRequest message or plain object to encode
             * @param [writer] Writer to encode to
             * @returns Writer
             */
            public static encode(message: muster.v1.ILockedUseExtendRequest, writer?: $protobuf.Writer): $protobuf.Writer;

            /**
             * Decodes a LockedUseExtendRequest message from the specified reader or buffer.
             * @param reader Reader or buffer to decode from
             * @param [length] Message length if known beforehand
             * @returns LockedUseExtendRequest
             * @throws {Error} If the payload is not a reader or valid buffer
             * @throws {$protobuf.util.ProtocolError} If required fields are missing
             */
            public static decode(reader: ($protobuf.Reader|Uint8Array), length?: number): muster.v1.LockedUseExtendRequest;

            /**
             * Gets the default type url for LockedUseExtendRequest
             * @param [typeUrlPrefix] your custom typeUrlPrefix(default "type.googleapis.com")
             * @returns The default type url
             */
            public static getTypeUrl(typeUrlPrefix?: string): string;
        }

        /** Properties of a LockedUseCancelRequest. */
        interface ILockedUseCancelRequest {

            /** LockedUseCancelRequest nonce */
            nonce?: (Uint8Array|null);

            /** LockedUseCancelRequest reason */
            reason?: (string|null);
        }

        /** Represents a LockedUseCancelRequest. */
        class LockedUseCancelRequest implements ILockedUseCancelRequest {

            /**
             * Constructs a new LockedUseCancelRequest.
             * @param [properties] Properties to set
             */
            constructor(properties?: muster.v1.ILockedUseCancelRequest);

            /** LockedUseCancelRequest nonce. */
            public nonce: Uint8Array;

            /** LockedUseCancelRequest reason. */
            public reason: string;

            /**
             * Creates a new LockedUseCancelRequest instance using the specified properties.
             * @param [properties] Properties to set
             * @returns LockedUseCancelRequest instance
             */
            public static create(properties?: muster.v1.ILockedUseCancelRequest): muster.v1.LockedUseCancelRequest;

            /**
             * Encodes the specified LockedUseCancelRequest message. Does not implicitly {@link muster.v1.LockedUseCancelRequest.verify|verify} messages.
             * @param message LockedUseCancelRequest message or plain object to encode
             * @param [writer] Writer to encode to
             * @returns Writer
             */
            public static encode(message: muster.v1.ILockedUseCancelRequest, writer?: $protobuf.Writer): $protobuf.Writer;

            /**
             * Decodes a LockedUseCancelRequest message from the specified reader or buffer.
             * @param reader Reader or buffer to decode from
             * @param [length] Message length if known beforehand
             * @returns LockedUseCancelRequest
             * @throws {Error} If the payload is not a reader or valid buffer
             * @throws {$protobuf.util.ProtocolError} If required fields are missing
             */
            public static decode(reader: ($protobuf.Reader|Uint8Array), length?: number): muster.v1.LockedUseCancelRequest;

            /**
             * Gets the default type url for LockedUseCancelRequest
             * @param [typeUrlPrefix] your custom typeUrlPrefix(default "type.googleapis.com")
             * @returns The default type url
             */
            public static getTypeUrl(typeUrlPrefix?: string): string;
        }

        /** Properties of a NetworkStatusRequest. */
        interface INetworkStatusRequest {
        }

        /** Represents a NetworkStatusRequest. */
        class NetworkStatusRequest implements INetworkStatusRequest {

            /**
             * Constructs a new NetworkStatusRequest.
             * @param [properties] Properties to set
             */
            constructor(properties?: muster.v1.INetworkStatusRequest);

            /**
             * Creates a new NetworkStatusRequest instance using the specified properties.
             * @param [properties] Properties to set
             * @returns NetworkStatusRequest instance
             */
            public static create(properties?: muster.v1.INetworkStatusRequest): muster.v1.NetworkStatusRequest;

            /**
             * Encodes the specified NetworkStatusRequest message. Does not implicitly {@link muster.v1.NetworkStatusRequest.verify|verify} messages.
             * @param message NetworkStatusRequest message or plain object to encode
             * @param [writer] Writer to encode to
             * @returns Writer
             */
            public static encode(message: muster.v1.INetworkStatusRequest, writer?: $protobuf.Writer): $protobuf.Writer;

            /**
             * Decodes a NetworkStatusRequest message from the specified reader or buffer.
             * @param reader Reader or buffer to decode from
             * @param [length] Message length if known beforehand
             * @returns NetworkStatusRequest
             * @throws {Error} If the payload is not a reader or valid buffer
             * @throws {$protobuf.util.ProtocolError} If required fields are missing
             */
            public static decode(reader: ($protobuf.Reader|Uint8Array), length?: number): muster.v1.NetworkStatusRequest;

            /**
             * Gets the default type url for NetworkStatusRequest
             * @param [typeUrlPrefix] your custom typeUrlPrefix(default "type.googleapis.com")
             * @returns The default type url
             */
            public static getTypeUrl(typeUrlPrefix?: string): string;
        }

        /** Properties of a NetworkStatus. */
        interface INetworkStatus {

            /** NetworkStatus hasNetwork */
            hasNetwork?: (boolean|null);

            /** NetworkStatus networkId */
            networkId?: (string|null);

            /** NetworkStatus name */
            name?: (string|null);

            /** NetworkStatus vnetCidr */
            vnetCidr?: (string|null);

            /** NetworkStatus selfId */
            selfId?: (string|null);

            /** NetworkStatus members */
            members?: (muster.v1.IMemberView[]|null);

            /** NetworkStatus relay */
            relay?: (string|null);

            /** NetworkStatus reflectedAddr */
            reflectedAddr?: (string|null);

            /** NetworkStatus pendingJoins */
            pendingJoins?: (number|null);

            /** NetworkStatus accessMode */
            accessMode?: (string|null);
        }

        /** Represents a NetworkStatus. */
        class NetworkStatus implements INetworkStatus {

            /**
             * Constructs a new NetworkStatus.
             * @param [properties] Properties to set
             */
            constructor(properties?: muster.v1.INetworkStatus);

            /** NetworkStatus hasNetwork. */
            public hasNetwork: boolean;

            /** NetworkStatus networkId. */
            public networkId: string;

            /** NetworkStatus name. */
            public name: string;

            /** NetworkStatus vnetCidr. */
            public vnetCidr: string;

            /** NetworkStatus selfId. */
            public selfId: string;

            /** NetworkStatus members. */
            public members: muster.v1.IMemberView[];

            /** NetworkStatus relay. */
            public relay: string;

            /** NetworkStatus reflectedAddr. */
            public reflectedAddr: string;

            /** NetworkStatus pendingJoins. */
            public pendingJoins: number;

            /** NetworkStatus accessMode. */
            public accessMode: string;

            /**
             * Creates a new NetworkStatus instance using the specified properties.
             * @param [properties] Properties to set
             * @returns NetworkStatus instance
             */
            public static create(properties?: muster.v1.INetworkStatus): muster.v1.NetworkStatus;

            /**
             * Encodes the specified NetworkStatus message. Does not implicitly {@link muster.v1.NetworkStatus.verify|verify} messages.
             * @param message NetworkStatus message or plain object to encode
             * @param [writer] Writer to encode to
             * @returns Writer
             */
            public static encode(message: muster.v1.INetworkStatus, writer?: $protobuf.Writer): $protobuf.Writer;

            /**
             * Decodes a NetworkStatus message from the specified reader or buffer.
             * @param reader Reader or buffer to decode from
             * @param [length] Message length if known beforehand
             * @returns NetworkStatus
             * @throws {Error} If the payload is not a reader or valid buffer
             * @throws {$protobuf.util.ProtocolError} If required fields are missing
             */
            public static decode(reader: ($protobuf.Reader|Uint8Array), length?: number): muster.v1.NetworkStatus;

            /**
             * Gets the default type url for NetworkStatus
             * @param [typeUrlPrefix] your custom typeUrlPrefix(default "type.googleapis.com")
             * @returns The default type url
             */
            public static getTypeUrl(typeUrlPrefix?: string): string;
        }

        /** Properties of a MemberView. */
        interface IMemberView {

            /** MemberView deviceId */
            deviceId?: (string|null);

            /** MemberView fingerprint */
            fingerprint?: (string|null);

            /** MemberView name */
            name?: (string|null);

            /** MemberView kind */
            kind?: (string|null);

            /** MemberView role */
            role?: (string|null);

            /** MemberView vip */
            vip?: (string|null);

            /** MemberView scopes */
            scopes?: (string[]|null);

            /** MemberView isSelf */
            isSelf?: (boolean|null);

            /** MemberView connected */
            connected?: (boolean|null);

            /** MemberView path */
            path?: (string|null);

            /** MemberView rttMs */
            rttMs?: (number|null);

            /** MemberView connectionStatus */
            connectionStatus?: (string|null);

            /** MemberView version */
            version?: (string|null);

            /** MemberView commit */
            commit?: (string|null);

            /** MemberView link */
            link?: (string|null);

            /** MemberView presence */
            presence?: (string|null);

            /** MemberView presenceEnrolled */
            presenceEnrolled?: (boolean|null);

            /** MemberView desktopAccess */
            desktopAccess?: (muster.v1.DesktopAccess|null);
        }

        /** Represents a MemberView. */
        class MemberView implements IMemberView {

            /**
             * Constructs a new MemberView.
             * @param [properties] Properties to set
             */
            constructor(properties?: muster.v1.IMemberView);

            /** MemberView deviceId. */
            public deviceId: string;

            /** MemberView fingerprint. */
            public fingerprint: string;

            /** MemberView name. */
            public name: string;

            /** MemberView kind. */
            public kind: string;

            /** MemberView role. */
            public role: string;

            /** MemberView vip. */
            public vip: string;

            /** MemberView scopes. */
            public scopes: string[];

            /** MemberView isSelf. */
            public isSelf: boolean;

            /** MemberView connected. */
            public connected: boolean;

            /** MemberView path. */
            public path: string;

            /** MemberView rttMs. */
            public rttMs: number;

            /** MemberView connectionStatus. */
            public connectionStatus: string;

            /** MemberView version. */
            public version: string;

            /** MemberView commit. */
            public commit: string;

            /** MemberView link. */
            public link: string;

            /** MemberView presence. */
            public presence: string;

            /** MemberView presenceEnrolled. */
            public presenceEnrolled?: (boolean|null);

            /** MemberView desktopAccess. */
            public desktopAccess: muster.v1.DesktopAccess;

            /**
             * Creates a new MemberView instance using the specified properties.
             * @param [properties] Properties to set
             * @returns MemberView instance
             */
            public static create(properties?: muster.v1.IMemberView): muster.v1.MemberView;

            /**
             * Encodes the specified MemberView message. Does not implicitly {@link muster.v1.MemberView.verify|verify} messages.
             * @param message MemberView message or plain object to encode
             * @param [writer] Writer to encode to
             * @returns Writer
             */
            public static encode(message: muster.v1.IMemberView, writer?: $protobuf.Writer): $protobuf.Writer;

            /**
             * Decodes a MemberView message from the specified reader or buffer.
             * @param reader Reader or buffer to decode from
             * @param [length] Message length if known beforehand
             * @returns MemberView
             * @throws {Error} If the payload is not a reader or valid buffer
             * @throws {$protobuf.util.ProtocolError} If required fields are missing
             */
            public static decode(reader: ($protobuf.Reader|Uint8Array), length?: number): muster.v1.MemberView;

            /**
             * Gets the default type url for MemberView
             * @param [typeUrlPrefix] your custom typeUrlPrefix(default "type.googleapis.com")
             * @returns The default type url
             */
            public static getTypeUrl(typeUrlPrefix?: string): string;
        }

        /** Properties of a NetworkCreateRequest. */
        interface INetworkCreateRequest {

            /** NetworkCreateRequest name */
            name?: (string|null);

            /** NetworkCreateRequest vnetCidr */
            vnetCidr?: (string|null);
        }

        /** Represents a NetworkCreateRequest. */
        class NetworkCreateRequest implements INetworkCreateRequest {

            /**
             * Constructs a new NetworkCreateRequest.
             * @param [properties] Properties to set
             */
            constructor(properties?: muster.v1.INetworkCreateRequest);

            /** NetworkCreateRequest name. */
            public name: string;

            /** NetworkCreateRequest vnetCidr. */
            public vnetCidr: string;

            /**
             * Creates a new NetworkCreateRequest instance using the specified properties.
             * @param [properties] Properties to set
             * @returns NetworkCreateRequest instance
             */
            public static create(properties?: muster.v1.INetworkCreateRequest): muster.v1.NetworkCreateRequest;

            /**
             * Encodes the specified NetworkCreateRequest message. Does not implicitly {@link muster.v1.NetworkCreateRequest.verify|verify} messages.
             * @param message NetworkCreateRequest message or plain object to encode
             * @param [writer] Writer to encode to
             * @returns Writer
             */
            public static encode(message: muster.v1.INetworkCreateRequest, writer?: $protobuf.Writer): $protobuf.Writer;

            /**
             * Decodes a NetworkCreateRequest message from the specified reader or buffer.
             * @param reader Reader or buffer to decode from
             * @param [length] Message length if known beforehand
             * @returns NetworkCreateRequest
             * @throws {Error} If the payload is not a reader or valid buffer
             * @throws {$protobuf.util.ProtocolError} If required fields are missing
             */
            public static decode(reader: ($protobuf.Reader|Uint8Array), length?: number): muster.v1.NetworkCreateRequest;

            /**
             * Gets the default type url for NetworkCreateRequest
             * @param [typeUrlPrefix] your custom typeUrlPrefix(default "type.googleapis.com")
             * @returns The default type url
             */
            public static getTypeUrl(typeUrlPrefix?: string): string;
        }

        /** Properties of a NetworkInviteRequest. */
        interface INetworkInviteRequest {

            /** NetworkInviteRequest ttlSecs */
            ttlSecs?: (number|null);
        }

        /** Represents a NetworkInviteRequest. */
        class NetworkInviteRequest implements INetworkInviteRequest {

            /**
             * Constructs a new NetworkInviteRequest.
             * @param [properties] Properties to set
             */
            constructor(properties?: muster.v1.INetworkInviteRequest);

            /** NetworkInviteRequest ttlSecs. */
            public ttlSecs: number;

            /**
             * Creates a new NetworkInviteRequest instance using the specified properties.
             * @param [properties] Properties to set
             * @returns NetworkInviteRequest instance
             */
            public static create(properties?: muster.v1.INetworkInviteRequest): muster.v1.NetworkInviteRequest;

            /**
             * Encodes the specified NetworkInviteRequest message. Does not implicitly {@link muster.v1.NetworkInviteRequest.verify|verify} messages.
             * @param message NetworkInviteRequest message or plain object to encode
             * @param [writer] Writer to encode to
             * @returns Writer
             */
            public static encode(message: muster.v1.INetworkInviteRequest, writer?: $protobuf.Writer): $protobuf.Writer;

            /**
             * Decodes a NetworkInviteRequest message from the specified reader or buffer.
             * @param reader Reader or buffer to decode from
             * @param [length] Message length if known beforehand
             * @returns NetworkInviteRequest
             * @throws {Error} If the payload is not a reader or valid buffer
             * @throws {$protobuf.util.ProtocolError} If required fields are missing
             */
            public static decode(reader: ($protobuf.Reader|Uint8Array), length?: number): muster.v1.NetworkInviteRequest;

            /**
             * Gets the default type url for NetworkInviteRequest
             * @param [typeUrlPrefix] your custom typeUrlPrefix(default "type.googleapis.com")
             * @returns The default type url
             */
            public static getTypeUrl(typeUrlPrefix?: string): string;
        }

        /** Properties of an InviteText. */
        interface IInviteText {

            /** InviteText text */
            text?: (string|null);

            /** InviteText expiresUnix */
            expiresUnix?: (number|Long|null);
        }

        /** Represents an InviteText. */
        class InviteText implements IInviteText {

            /**
             * Constructs a new InviteText.
             * @param [properties] Properties to set
             */
            constructor(properties?: muster.v1.IInviteText);

            /** InviteText text. */
            public text: string;

            /** InviteText expiresUnix. */
            public expiresUnix: (number|Long);

            /**
             * Creates a new InviteText instance using the specified properties.
             * @param [properties] Properties to set
             * @returns InviteText instance
             */
            public static create(properties?: muster.v1.IInviteText): muster.v1.InviteText;

            /**
             * Encodes the specified InviteText message. Does not implicitly {@link muster.v1.InviteText.verify|verify} messages.
             * @param message InviteText message or plain object to encode
             * @param [writer] Writer to encode to
             * @returns Writer
             */
            public static encode(message: muster.v1.IInviteText, writer?: $protobuf.Writer): $protobuf.Writer;

            /**
             * Decodes an InviteText message from the specified reader or buffer.
             * @param reader Reader or buffer to decode from
             * @param [length] Message length if known beforehand
             * @returns InviteText
             * @throws {Error} If the payload is not a reader or valid buffer
             * @throws {$protobuf.util.ProtocolError} If required fields are missing
             */
            public static decode(reader: ($protobuf.Reader|Uint8Array), length?: number): muster.v1.InviteText;

            /**
             * Gets the default type url for InviteText
             * @param [typeUrlPrefix] your custom typeUrlPrefix(default "type.googleapis.com")
             * @returns The default type url
             */
            public static getTypeUrl(typeUrlPrefix?: string): string;
        }

        /** Properties of a NetworkJoinRequest. */
        interface INetworkJoinRequest {

            /** NetworkJoinRequest inviteText */
            inviteText?: (string|null);

            /** NetworkJoinRequest deviceName */
            deviceName?: (string|null);

            /** NetworkJoinRequest deviceKind */
            deviceKind?: (string|null);
        }

        /** Represents a NetworkJoinRequest. */
        class NetworkJoinRequest implements INetworkJoinRequest {

            /**
             * Constructs a new NetworkJoinRequest.
             * @param [properties] Properties to set
             */
            constructor(properties?: muster.v1.INetworkJoinRequest);

            /** NetworkJoinRequest inviteText. */
            public inviteText: string;

            /** NetworkJoinRequest deviceName. */
            public deviceName: string;

            /** NetworkJoinRequest deviceKind. */
            public deviceKind: string;

            /**
             * Creates a new NetworkJoinRequest instance using the specified properties.
             * @param [properties] Properties to set
             * @returns NetworkJoinRequest instance
             */
            public static create(properties?: muster.v1.INetworkJoinRequest): muster.v1.NetworkJoinRequest;

            /**
             * Encodes the specified NetworkJoinRequest message. Does not implicitly {@link muster.v1.NetworkJoinRequest.verify|verify} messages.
             * @param message NetworkJoinRequest message or plain object to encode
             * @param [writer] Writer to encode to
             * @returns Writer
             */
            public static encode(message: muster.v1.INetworkJoinRequest, writer?: $protobuf.Writer): $protobuf.Writer;

            /**
             * Decodes a NetworkJoinRequest message from the specified reader or buffer.
             * @param reader Reader or buffer to decode from
             * @param [length] Message length if known beforehand
             * @returns NetworkJoinRequest
             * @throws {Error} If the payload is not a reader or valid buffer
             * @throws {$protobuf.util.ProtocolError} If required fields are missing
             */
            public static decode(reader: ($protobuf.Reader|Uint8Array), length?: number): muster.v1.NetworkJoinRequest;

            /**
             * Gets the default type url for NetworkJoinRequest
             * @param [typeUrlPrefix] your custom typeUrlPrefix(default "type.googleapis.com")
             * @returns The default type url
             */
            public static getTypeUrl(typeUrlPrefix?: string): string;
        }

        /** Properties of a JoinProgress. */
        interface IJoinProgress {

            /** JoinProgress phase */
            phase?: (muster.v1.JoinProgress.Phase|null);

            /** JoinProgress message */
            message?: (string|null);
        }

        /** Represents a JoinProgress. */
        class JoinProgress implements IJoinProgress {

            /**
             * Constructs a new JoinProgress.
             * @param [properties] Properties to set
             */
            constructor(properties?: muster.v1.IJoinProgress);

            /** JoinProgress phase. */
            public phase: muster.v1.JoinProgress.Phase;

            /** JoinProgress message. */
            public message: string;

            /**
             * Creates a new JoinProgress instance using the specified properties.
             * @param [properties] Properties to set
             * @returns JoinProgress instance
             */
            public static create(properties?: muster.v1.IJoinProgress): muster.v1.JoinProgress;

            /**
             * Encodes the specified JoinProgress message. Does not implicitly {@link muster.v1.JoinProgress.verify|verify} messages.
             * @param message JoinProgress message or plain object to encode
             * @param [writer] Writer to encode to
             * @returns Writer
             */
            public static encode(message: muster.v1.IJoinProgress, writer?: $protobuf.Writer): $protobuf.Writer;

            /**
             * Decodes a JoinProgress message from the specified reader or buffer.
             * @param reader Reader or buffer to decode from
             * @param [length] Message length if known beforehand
             * @returns JoinProgress
             * @throws {Error} If the payload is not a reader or valid buffer
             * @throws {$protobuf.util.ProtocolError} If required fields are missing
             */
            public static decode(reader: ($protobuf.Reader|Uint8Array), length?: number): muster.v1.JoinProgress;

            /**
             * Gets the default type url for JoinProgress
             * @param [typeUrlPrefix] your custom typeUrlPrefix(default "type.googleapis.com")
             * @returns The default type url
             */
            public static getTypeUrl(typeUrlPrefix?: string): string;
        }

        namespace JoinProgress {

            /** Phase enum. */
            enum Phase {
                CONNECTING = 0,
                WAITING_APPROVAL = 1,
                JOINED = 2,
                FAILED = 3
            }
        }

        /** Properties of a NetworkPendingRequest. */
        interface INetworkPendingRequest {
        }

        /** Represents a NetworkPendingRequest. */
        class NetworkPendingRequest implements INetworkPendingRequest {

            /**
             * Constructs a new NetworkPendingRequest.
             * @param [properties] Properties to set
             */
            constructor(properties?: muster.v1.INetworkPendingRequest);

            /**
             * Creates a new NetworkPendingRequest instance using the specified properties.
             * @param [properties] Properties to set
             * @returns NetworkPendingRequest instance
             */
            public static create(properties?: muster.v1.INetworkPendingRequest): muster.v1.NetworkPendingRequest;

            /**
             * Encodes the specified NetworkPendingRequest message. Does not implicitly {@link muster.v1.NetworkPendingRequest.verify|verify} messages.
             * @param message NetworkPendingRequest message or plain object to encode
             * @param [writer] Writer to encode to
             * @returns Writer
             */
            public static encode(message: muster.v1.INetworkPendingRequest, writer?: $protobuf.Writer): $protobuf.Writer;

            /**
             * Decodes a NetworkPendingRequest message from the specified reader or buffer.
             * @param reader Reader or buffer to decode from
             * @param [length] Message length if known beforehand
             * @returns NetworkPendingRequest
             * @throws {Error} If the payload is not a reader or valid buffer
             * @throws {$protobuf.util.ProtocolError} If required fields are missing
             */
            public static decode(reader: ($protobuf.Reader|Uint8Array), length?: number): muster.v1.NetworkPendingRequest;

            /**
             * Gets the default type url for NetworkPendingRequest
             * @param [typeUrlPrefix] your custom typeUrlPrefix(default "type.googleapis.com")
             * @returns The default type url
             */
            public static getTypeUrl(typeUrlPrefix?: string): string;
        }

        /** Properties of a PendingJoins. */
        interface IPendingJoins {

            /** PendingJoins joins */
            joins?: (muster.v1.IPendingJoin[]|null);
        }

        /** Represents a PendingJoins. */
        class PendingJoins implements IPendingJoins {

            /**
             * Constructs a new PendingJoins.
             * @param [properties] Properties to set
             */
            constructor(properties?: muster.v1.IPendingJoins);

            /** PendingJoins joins. */
            public joins: muster.v1.IPendingJoin[];

            /**
             * Creates a new PendingJoins instance using the specified properties.
             * @param [properties] Properties to set
             * @returns PendingJoins instance
             */
            public static create(properties?: muster.v1.IPendingJoins): muster.v1.PendingJoins;

            /**
             * Encodes the specified PendingJoins message. Does not implicitly {@link muster.v1.PendingJoins.verify|verify} messages.
             * @param message PendingJoins message or plain object to encode
             * @param [writer] Writer to encode to
             * @returns Writer
             */
            public static encode(message: muster.v1.IPendingJoins, writer?: $protobuf.Writer): $protobuf.Writer;

            /**
             * Decodes a PendingJoins message from the specified reader or buffer.
             * @param reader Reader or buffer to decode from
             * @param [length] Message length if known beforehand
             * @returns PendingJoins
             * @throws {Error} If the payload is not a reader or valid buffer
             * @throws {$protobuf.util.ProtocolError} If required fields are missing
             */
            public static decode(reader: ($protobuf.Reader|Uint8Array), length?: number): muster.v1.PendingJoins;

            /**
             * Gets the default type url for PendingJoins
             * @param [typeUrlPrefix] your custom typeUrlPrefix(default "type.googleapis.com")
             * @returns The default type url
             */
            public static getTypeUrl(typeUrlPrefix?: string): string;
        }

        /** Properties of a PendingJoin. */
        interface IPendingJoin {

            /** PendingJoin inviteId */
            inviteId?: (string|null);

            /** PendingJoin deviceId */
            deviceId?: (string|null);

            /** PendingJoin fingerprint */
            fingerprint?: (string|null);

            /** PendingJoin name */
            name?: (string|null);

            /** PendingJoin kind */
            kind?: (string|null);
        }

        /** Represents a PendingJoin. */
        class PendingJoin implements IPendingJoin {

            /**
             * Constructs a new PendingJoin.
             * @param [properties] Properties to set
             */
            constructor(properties?: muster.v1.IPendingJoin);

            /** PendingJoin inviteId. */
            public inviteId: string;

            /** PendingJoin deviceId. */
            public deviceId: string;

            /** PendingJoin fingerprint. */
            public fingerprint: string;

            /** PendingJoin name. */
            public name: string;

            /** PendingJoin kind. */
            public kind: string;

            /**
             * Creates a new PendingJoin instance using the specified properties.
             * @param [properties] Properties to set
             * @returns PendingJoin instance
             */
            public static create(properties?: muster.v1.IPendingJoin): muster.v1.PendingJoin;

            /**
             * Encodes the specified PendingJoin message. Does not implicitly {@link muster.v1.PendingJoin.verify|verify} messages.
             * @param message PendingJoin message or plain object to encode
             * @param [writer] Writer to encode to
             * @returns Writer
             */
            public static encode(message: muster.v1.IPendingJoin, writer?: $protobuf.Writer): $protobuf.Writer;

            /**
             * Decodes a PendingJoin message from the specified reader or buffer.
             * @param reader Reader or buffer to decode from
             * @param [length] Message length if known beforehand
             * @returns PendingJoin
             * @throws {Error} If the payload is not a reader or valid buffer
             * @throws {$protobuf.util.ProtocolError} If required fields are missing
             */
            public static decode(reader: ($protobuf.Reader|Uint8Array), length?: number): muster.v1.PendingJoin;

            /**
             * Gets the default type url for PendingJoin
             * @param [typeUrlPrefix] your custom typeUrlPrefix(default "type.googleapis.com")
             * @returns The default type url
             */
            public static getTypeUrl(typeUrlPrefix?: string): string;
        }

        /** Properties of a NetworkDecideRequest. */
        interface INetworkDecideRequest {

            /** NetworkDecideRequest deviceId */
            deviceId?: (string|null);

            /** NetworkDecideRequest approve */
            approve?: (boolean|null);

            /** NetworkDecideRequest scopes */
            scopes?: (string[]|null);

            /** NetworkDecideRequest reason */
            reason?: (string|null);
        }

        /** Represents a NetworkDecideRequest. */
        class NetworkDecideRequest implements INetworkDecideRequest {

            /**
             * Constructs a new NetworkDecideRequest.
             * @param [properties] Properties to set
             */
            constructor(properties?: muster.v1.INetworkDecideRequest);

            /** NetworkDecideRequest deviceId. */
            public deviceId: string;

            /** NetworkDecideRequest approve. */
            public approve: boolean;

            /** NetworkDecideRequest scopes. */
            public scopes: string[];

            /** NetworkDecideRequest reason. */
            public reason: string;

            /**
             * Creates a new NetworkDecideRequest instance using the specified properties.
             * @param [properties] Properties to set
             * @returns NetworkDecideRequest instance
             */
            public static create(properties?: muster.v1.INetworkDecideRequest): muster.v1.NetworkDecideRequest;

            /**
             * Encodes the specified NetworkDecideRequest message. Does not implicitly {@link muster.v1.NetworkDecideRequest.verify|verify} messages.
             * @param message NetworkDecideRequest message or plain object to encode
             * @param [writer] Writer to encode to
             * @returns Writer
             */
            public static encode(message: muster.v1.INetworkDecideRequest, writer?: $protobuf.Writer): $protobuf.Writer;

            /**
             * Decodes a NetworkDecideRequest message from the specified reader or buffer.
             * @param reader Reader or buffer to decode from
             * @param [length] Message length if known beforehand
             * @returns NetworkDecideRequest
             * @throws {Error} If the payload is not a reader or valid buffer
             * @throws {$protobuf.util.ProtocolError} If required fields are missing
             */
            public static decode(reader: ($protobuf.Reader|Uint8Array), length?: number): muster.v1.NetworkDecideRequest;

            /**
             * Gets the default type url for NetworkDecideRequest
             * @param [typeUrlPrefix] your custom typeUrlPrefix(default "type.googleapis.com")
             * @returns The default type url
             */
            public static getTypeUrl(typeUrlPrefix?: string): string;
        }

        /** Properties of a NetworkRemoveRequest. */
        interface INetworkRemoveRequest {

            /** NetworkRemoveRequest deviceId */
            deviceId?: (string|null);
        }

        /** Represents a NetworkRemoveRequest. */
        class NetworkRemoveRequest implements INetworkRemoveRequest {

            /**
             * Constructs a new NetworkRemoveRequest.
             * @param [properties] Properties to set
             */
            constructor(properties?: muster.v1.INetworkRemoveRequest);

            /** NetworkRemoveRequest deviceId. */
            public deviceId: string;

            /**
             * Creates a new NetworkRemoveRequest instance using the specified properties.
             * @param [properties] Properties to set
             * @returns NetworkRemoveRequest instance
             */
            public static create(properties?: muster.v1.INetworkRemoveRequest): muster.v1.NetworkRemoveRequest;

            /**
             * Encodes the specified NetworkRemoveRequest message. Does not implicitly {@link muster.v1.NetworkRemoveRequest.verify|verify} messages.
             * @param message NetworkRemoveRequest message or plain object to encode
             * @param [writer] Writer to encode to
             * @returns Writer
             */
            public static encode(message: muster.v1.INetworkRemoveRequest, writer?: $protobuf.Writer): $protobuf.Writer;

            /**
             * Decodes a NetworkRemoveRequest message from the specified reader or buffer.
             * @param reader Reader or buffer to decode from
             * @param [length] Message length if known beforehand
             * @returns NetworkRemoveRequest
             * @throws {Error} If the payload is not a reader or valid buffer
             * @throws {$protobuf.util.ProtocolError} If required fields are missing
             */
            public static decode(reader: ($protobuf.Reader|Uint8Array), length?: number): muster.v1.NetworkRemoveRequest;

            /**
             * Gets the default type url for NetworkRemoveRequest
             * @param [typeUrlPrefix] your custom typeUrlPrefix(default "type.googleapis.com")
             * @returns The default type url
             */
            public static getTypeUrl(typeUrlPrefix?: string): string;
        }

        /** Properties of a NetworkRenameRequest. */
        interface INetworkRenameRequest {

            /** NetworkRenameRequest deviceId */
            deviceId?: (string|null);

            /** NetworkRenameRequest name */
            name?: (string|null);
        }

        /** Represents a NetworkRenameRequest. */
        class NetworkRenameRequest implements INetworkRenameRequest {

            /**
             * Constructs a new NetworkRenameRequest.
             * @param [properties] Properties to set
             */
            constructor(properties?: muster.v1.INetworkRenameRequest);

            /** NetworkRenameRequest deviceId. */
            public deviceId: string;

            /** NetworkRenameRequest name. */
            public name: string;

            /**
             * Creates a new NetworkRenameRequest instance using the specified properties.
             * @param [properties] Properties to set
             * @returns NetworkRenameRequest instance
             */
            public static create(properties?: muster.v1.INetworkRenameRequest): muster.v1.NetworkRenameRequest;

            /**
             * Encodes the specified NetworkRenameRequest message. Does not implicitly {@link muster.v1.NetworkRenameRequest.verify|verify} messages.
             * @param message NetworkRenameRequest message or plain object to encode
             * @param [writer] Writer to encode to
             * @returns Writer
             */
            public static encode(message: muster.v1.INetworkRenameRequest, writer?: $protobuf.Writer): $protobuf.Writer;

            /**
             * Decodes a NetworkRenameRequest message from the specified reader or buffer.
             * @param reader Reader or buffer to decode from
             * @param [length] Message length if known beforehand
             * @returns NetworkRenameRequest
             * @throws {Error} If the payload is not a reader or valid buffer
             * @throws {$protobuf.util.ProtocolError} If required fields are missing
             */
            public static decode(reader: ($protobuf.Reader|Uint8Array), length?: number): muster.v1.NetworkRenameRequest;

            /**
             * Gets the default type url for NetworkRenameRequest
             * @param [typeUrlPrefix] your custom typeUrlPrefix(default "type.googleapis.com")
             * @returns The default type url
             */
            public static getTypeUrl(typeUrlPrefix?: string): string;
        }

        /** Properties of a NetworkSetScopesRequest. */
        interface INetworkSetScopesRequest {

            /** NetworkSetScopesRequest deviceId */
            deviceId?: (string|null);

            /** NetworkSetScopesRequest scopes */
            scopes?: (string[]|null);

            /** NetworkSetScopesRequest role */
            role?: (string|null);
        }

        /** Represents a NetworkSetScopesRequest. */
        class NetworkSetScopesRequest implements INetworkSetScopesRequest {

            /**
             * Constructs a new NetworkSetScopesRequest.
             * @param [properties] Properties to set
             */
            constructor(properties?: muster.v1.INetworkSetScopesRequest);

            /** NetworkSetScopesRequest deviceId. */
            public deviceId: string;

            /** NetworkSetScopesRequest scopes. */
            public scopes: string[];

            /** NetworkSetScopesRequest role. */
            public role: string;

            /**
             * Creates a new NetworkSetScopesRequest instance using the specified properties.
             * @param [properties] Properties to set
             * @returns NetworkSetScopesRequest instance
             */
            public static create(properties?: muster.v1.INetworkSetScopesRequest): muster.v1.NetworkSetScopesRequest;

            /**
             * Encodes the specified NetworkSetScopesRequest message. Does not implicitly {@link muster.v1.NetworkSetScopesRequest.verify|verify} messages.
             * @param message NetworkSetScopesRequest message or plain object to encode
             * @param [writer] Writer to encode to
             * @returns Writer
             */
            public static encode(message: muster.v1.INetworkSetScopesRequest, writer?: $protobuf.Writer): $protobuf.Writer;

            /**
             * Decodes a NetworkSetScopesRequest message from the specified reader or buffer.
             * @param reader Reader or buffer to decode from
             * @param [length] Message length if known beforehand
             * @returns NetworkSetScopesRequest
             * @throws {Error} If the payload is not a reader or valid buffer
             * @throws {$protobuf.util.ProtocolError} If required fields are missing
             */
            public static decode(reader: ($protobuf.Reader|Uint8Array), length?: number): muster.v1.NetworkSetScopesRequest;

            /**
             * Gets the default type url for NetworkSetScopesRequest
             * @param [typeUrlPrefix] your custom typeUrlPrefix(default "type.googleapis.com")
             * @returns The default type url
             */
            public static getTypeUrl(typeUrlPrefix?: string): string;
        }

        /** Properties of a NetworkSetAccessModeRequest. */
        interface INetworkSetAccessModeRequest {

            /** NetworkSetAccessModeRequest mode */
            mode?: (string|null);
        }

        /** Represents a NetworkSetAccessModeRequest. */
        class NetworkSetAccessModeRequest implements INetworkSetAccessModeRequest {

            /**
             * Constructs a new NetworkSetAccessModeRequest.
             * @param [properties] Properties to set
             */
            constructor(properties?: muster.v1.INetworkSetAccessModeRequest);

            /** NetworkSetAccessModeRequest mode. */
            public mode: string;

            /**
             * Creates a new NetworkSetAccessModeRequest instance using the specified properties.
             * @param [properties] Properties to set
             * @returns NetworkSetAccessModeRequest instance
             */
            public static create(properties?: muster.v1.INetworkSetAccessModeRequest): muster.v1.NetworkSetAccessModeRequest;

            /**
             * Encodes the specified NetworkSetAccessModeRequest message. Does not implicitly {@link muster.v1.NetworkSetAccessModeRequest.verify|verify} messages.
             * @param message NetworkSetAccessModeRequest message or plain object to encode
             * @param [writer] Writer to encode to
             * @returns Writer
             */
            public static encode(message: muster.v1.INetworkSetAccessModeRequest, writer?: $protobuf.Writer): $protobuf.Writer;

            /**
             * Decodes a NetworkSetAccessModeRequest message from the specified reader or buffer.
             * @param reader Reader or buffer to decode from
             * @param [length] Message length if known beforehand
             * @returns NetworkSetAccessModeRequest
             * @throws {Error} If the payload is not a reader or valid buffer
             * @throws {$protobuf.util.ProtocolError} If required fields are missing
             */
            public static decode(reader: ($protobuf.Reader|Uint8Array), length?: number): muster.v1.NetworkSetAccessModeRequest;

            /**
             * Gets the default type url for NetworkSetAccessModeRequest
             * @param [typeUrlPrefix] your custom typeUrlPrefix(default "type.googleapis.com")
             * @returns The default type url
             */
            public static getTypeUrl(typeUrlPrefix?: string): string;
        }

        /** Properties of a PolicyGetRequest. */
        interface IPolicyGetRequest {
        }

        /** Represents a PolicyGetRequest. */
        class PolicyGetRequest implements IPolicyGetRequest {

            /**
             * Constructs a new PolicyGetRequest.
             * @param [properties] Properties to set
             */
            constructor(properties?: muster.v1.IPolicyGetRequest);

            /**
             * Creates a new PolicyGetRequest instance using the specified properties.
             * @param [properties] Properties to set
             * @returns PolicyGetRequest instance
             */
            public static create(properties?: muster.v1.IPolicyGetRequest): muster.v1.PolicyGetRequest;

            /**
             * Encodes the specified PolicyGetRequest message. Does not implicitly {@link muster.v1.PolicyGetRequest.verify|verify} messages.
             * @param message PolicyGetRequest message or plain object to encode
             * @param [writer] Writer to encode to
             * @returns Writer
             */
            public static encode(message: muster.v1.IPolicyGetRequest, writer?: $protobuf.Writer): $protobuf.Writer;

            /**
             * Decodes a PolicyGetRequest message from the specified reader or buffer.
             * @param reader Reader or buffer to decode from
             * @param [length] Message length if known beforehand
             * @returns PolicyGetRequest
             * @throws {Error} If the payload is not a reader or valid buffer
             * @throws {$protobuf.util.ProtocolError} If required fields are missing
             */
            public static decode(reader: ($protobuf.Reader|Uint8Array), length?: number): muster.v1.PolicyGetRequest;

            /**
             * Gets the default type url for PolicyGetRequest
             * @param [typeUrlPrefix] your custom typeUrlPrefix(default "type.googleapis.com")
             * @returns The default type url
             */
            public static getTypeUrl(typeUrlPrefix?: string): string;
        }

        /** Properties of a Policy. */
        interface IPolicy {

            /** Policy openPorts */
            openPorts?: (string[]|null);

            /** Policy allowLockedControl */
            allowLockedControl?: (boolean|null);

            /** Policy axAllowlist */
            axAllowlist?: (string[]|null);

            /** Policy offerAgent */
            offerAgent?: (boolean|null);

            /** Policy offerTerminal */
            offerTerminal?: (boolean|null);

            /** Policy offerTasks */
            offerTasks?: (boolean|null);

            /** Policy webWindow */
            webWindow?: (muster.v1.IWebWindow|null);

            /** Policy offerNetwork */
            offerNetwork?: (boolean|null);

            /** Policy serviceGrants */
            serviceGrants?: (muster.v1.IServiceGrants|null);
        }

        /** Represents a Policy. */
        class Policy implements IPolicy {

            /**
             * Constructs a new Policy.
             * @param [properties] Properties to set
             */
            constructor(properties?: muster.v1.IPolicy);

            /** Policy openPorts. */
            public openPorts: string[];

            /** Policy allowLockedControl. */
            public allowLockedControl: boolean;

            /** Policy axAllowlist. */
            public axAllowlist: string[];

            /** Policy offerAgent. */
            public offerAgent: boolean;

            /** Policy offerTerminal. */
            public offerTerminal: boolean;

            /** Policy offerTasks. */
            public offerTasks: boolean;

            /** Policy webWindow. */
            public webWindow?: (muster.v1.IWebWindow|null);

            /** Policy offerNetwork. */
            public offerNetwork?: (boolean|null);

            /** Policy serviceGrants. */
            public serviceGrants?: (muster.v1.IServiceGrants|null);

            /**
             * Creates a new Policy instance using the specified properties.
             * @param [properties] Properties to set
             * @returns Policy instance
             */
            public static create(properties?: muster.v1.IPolicy): muster.v1.Policy;

            /**
             * Encodes the specified Policy message. Does not implicitly {@link muster.v1.Policy.verify|verify} messages.
             * @param message Policy message or plain object to encode
             * @param [writer] Writer to encode to
             * @returns Writer
             */
            public static encode(message: muster.v1.IPolicy, writer?: $protobuf.Writer): $protobuf.Writer;

            /**
             * Decodes a Policy message from the specified reader or buffer.
             * @param reader Reader or buffer to decode from
             * @param [length] Message length if known beforehand
             * @returns Policy
             * @throws {Error} If the payload is not a reader or valid buffer
             * @throws {$protobuf.util.ProtocolError} If required fields are missing
             */
            public static decode(reader: ($protobuf.Reader|Uint8Array), length?: number): muster.v1.Policy;

            /**
             * Gets the default type url for Policy
             * @param [typeUrlPrefix] your custom typeUrlPrefix(default "type.googleapis.com")
             * @returns The default type url
             */
            public static getTypeUrl(typeUrlPrefix?: string): string;
        }

        /** Properties of a ServiceGrants. */
        interface IServiceGrants {

            /** ServiceGrants agents */
            agents?: (muster.v1.IGrantSet|null);

            /** ServiceGrants terminals */
            terminals?: (muster.v1.IGrantSet|null);

            /** ServiceGrants network */
            network?: (muster.v1.IGrantSet|null);

            /** ServiceGrants desktop */
            desktop?: (muster.v1.IGrantSet|null);

            /** ServiceGrants managesDesktop */
            managesDesktop?: (boolean|null);
        }

        /** Represents a ServiceGrants. */
        class ServiceGrants implements IServiceGrants {

            /**
             * Constructs a new ServiceGrants.
             * @param [properties] Properties to set
             */
            constructor(properties?: muster.v1.IServiceGrants);

            /** ServiceGrants agents. */
            public agents?: (muster.v1.IGrantSet|null);

            /** ServiceGrants terminals. */
            public terminals?: (muster.v1.IGrantSet|null);

            /** ServiceGrants network. */
            public network?: (muster.v1.IGrantSet|null);

            /** ServiceGrants desktop. */
            public desktop?: (muster.v1.IGrantSet|null);

            /** ServiceGrants managesDesktop. */
            public managesDesktop: boolean;

            /**
             * Creates a new ServiceGrants instance using the specified properties.
             * @param [properties] Properties to set
             * @returns ServiceGrants instance
             */
            public static create(properties?: muster.v1.IServiceGrants): muster.v1.ServiceGrants;

            /**
             * Encodes the specified ServiceGrants message. Does not implicitly {@link muster.v1.ServiceGrants.verify|verify} messages.
             * @param message ServiceGrants message or plain object to encode
             * @param [writer] Writer to encode to
             * @returns Writer
             */
            public static encode(message: muster.v1.IServiceGrants, writer?: $protobuf.Writer): $protobuf.Writer;

            /**
             * Decodes a ServiceGrants message from the specified reader or buffer.
             * @param reader Reader or buffer to decode from
             * @param [length] Message length if known beforehand
             * @returns ServiceGrants
             * @throws {Error} If the payload is not a reader or valid buffer
             * @throws {$protobuf.util.ProtocolError} If required fields are missing
             */
            public static decode(reader: ($protobuf.Reader|Uint8Array), length?: number): muster.v1.ServiceGrants;

            /**
             * Gets the default type url for ServiceGrants
             * @param [typeUrlPrefix] your custom typeUrlPrefix(default "type.googleapis.com")
             * @returns The default type url
             */
            public static getTypeUrl(typeUrlPrefix?: string): string;
        }

        /** Properties of a GrantSet. */
        interface IGrantSet {

            /** GrantSet allDevices */
            allDevices?: (boolean|null);

            /** GrantSet rules */
            rules?: (muster.v1.IDeviceGrant[]|null);
        }

        /** Represents a GrantSet. */
        class GrantSet implements IGrantSet {

            /**
             * Constructs a new GrantSet.
             * @param [properties] Properties to set
             */
            constructor(properties?: muster.v1.IGrantSet);

            /** GrantSet allDevices. */
            public allDevices: boolean;

            /** GrantSet rules. */
            public rules: muster.v1.IDeviceGrant[];

            /**
             * Creates a new GrantSet instance using the specified properties.
             * @param [properties] Properties to set
             * @returns GrantSet instance
             */
            public static create(properties?: muster.v1.IGrantSet): muster.v1.GrantSet;

            /**
             * Encodes the specified GrantSet message. Does not implicitly {@link muster.v1.GrantSet.verify|verify} messages.
             * @param message GrantSet message or plain object to encode
             * @param [writer] Writer to encode to
             * @returns Writer
             */
            public static encode(message: muster.v1.IGrantSet, writer?: $protobuf.Writer): $protobuf.Writer;

            /**
             * Decodes a GrantSet message from the specified reader or buffer.
             * @param reader Reader or buffer to decode from
             * @param [length] Message length if known beforehand
             * @returns GrantSet
             * @throws {Error} If the payload is not a reader or valid buffer
             * @throws {$protobuf.util.ProtocolError} If required fields are missing
             */
            public static decode(reader: ($protobuf.Reader|Uint8Array), length?: number): muster.v1.GrantSet;

            /**
             * Gets the default type url for GrantSet
             * @param [typeUrlPrefix] your custom typeUrlPrefix(default "type.googleapis.com")
             * @returns The default type url
             */
            public static getTypeUrl(typeUrlPrefix?: string): string;
        }

        /** Properties of a DeviceGrant. */
        interface IDeviceGrant {

            /** DeviceGrant keyboard */
            keyboard?: (boolean|null);

            /** DeviceGrant scope */
            scope?: (string|null);

            /** DeviceGrant deviceIds */
            deviceIds?: (string[]|null);
        }

        /** Represents a DeviceGrant. */
        class DeviceGrant implements IDeviceGrant {

            /**
             * Constructs a new DeviceGrant.
             * @param [properties] Properties to set
             */
            constructor(properties?: muster.v1.IDeviceGrant);

            /** DeviceGrant keyboard. */
            public keyboard: boolean;

            /** DeviceGrant scope. */
            public scope: string;

            /** DeviceGrant deviceIds. */
            public deviceIds: string[];

            /**
             * Creates a new DeviceGrant instance using the specified properties.
             * @param [properties] Properties to set
             * @returns DeviceGrant instance
             */
            public static create(properties?: muster.v1.IDeviceGrant): muster.v1.DeviceGrant;

            /**
             * Encodes the specified DeviceGrant message. Does not implicitly {@link muster.v1.DeviceGrant.verify|verify} messages.
             * @param message DeviceGrant message or plain object to encode
             * @param [writer] Writer to encode to
             * @returns Writer
             */
            public static encode(message: muster.v1.IDeviceGrant, writer?: $protobuf.Writer): $protobuf.Writer;

            /**
             * Decodes a DeviceGrant message from the specified reader or buffer.
             * @param reader Reader or buffer to decode from
             * @param [length] Message length if known beforehand
             * @returns DeviceGrant
             * @throws {Error} If the payload is not a reader or valid buffer
             * @throws {$protobuf.util.ProtocolError} If required fields are missing
             */
            public static decode(reader: ($protobuf.Reader|Uint8Array), length?: number): muster.v1.DeviceGrant;

            /**
             * Gets the default type url for DeviceGrant
             * @param [typeUrlPrefix] your custom typeUrlPrefix(default "type.googleapis.com")
             * @returns The default type url
             */
            public static getTypeUrl(typeUrlPrefix?: string): string;
        }

        /** Properties of a WebWindow. */
        interface IWebWindow {

            /** WebWindow origin */
            origin?: (string|null);
        }

        /** Represents a WebWindow. */
        class WebWindow implements IWebWindow {

            /**
             * Constructs a new WebWindow.
             * @param [properties] Properties to set
             */
            constructor(properties?: muster.v1.IWebWindow);

            /** WebWindow origin. */
            public origin: string;

            /**
             * Creates a new WebWindow instance using the specified properties.
             * @param [properties] Properties to set
             * @returns WebWindow instance
             */
            public static create(properties?: muster.v1.IWebWindow): muster.v1.WebWindow;

            /**
             * Encodes the specified WebWindow message. Does not implicitly {@link muster.v1.WebWindow.verify|verify} messages.
             * @param message WebWindow message or plain object to encode
             * @param [writer] Writer to encode to
             * @returns Writer
             */
            public static encode(message: muster.v1.IWebWindow, writer?: $protobuf.Writer): $protobuf.Writer;

            /**
             * Decodes a WebWindow message from the specified reader or buffer.
             * @param reader Reader or buffer to decode from
             * @param [length] Message length if known beforehand
             * @returns WebWindow
             * @throws {Error} If the payload is not a reader or valid buffer
             * @throws {$protobuf.util.ProtocolError} If required fields are missing
             */
            public static decode(reader: ($protobuf.Reader|Uint8Array), length?: number): muster.v1.WebWindow;

            /**
             * Gets the default type url for WebWindow
             * @param [typeUrlPrefix] your custom typeUrlPrefix(default "type.googleapis.com")
             * @returns The default type url
             */
            public static getTypeUrl(typeUrlPrefix?: string): string;
        }

        /** Properties of a PolicySetRequest. */
        interface IPolicySetRequest {

            /** PolicySetRequest policy */
            policy?: (muster.v1.IPolicy|null);
        }

        /** Represents a PolicySetRequest. */
        class PolicySetRequest implements IPolicySetRequest {

            /**
             * Constructs a new PolicySetRequest.
             * @param [properties] Properties to set
             */
            constructor(properties?: muster.v1.IPolicySetRequest);

            /** PolicySetRequest policy. */
            public policy?: (muster.v1.IPolicy|null);

            /**
             * Creates a new PolicySetRequest instance using the specified properties.
             * @param [properties] Properties to set
             * @returns PolicySetRequest instance
             */
            public static create(properties?: muster.v1.IPolicySetRequest): muster.v1.PolicySetRequest;

            /**
             * Encodes the specified PolicySetRequest message. Does not implicitly {@link muster.v1.PolicySetRequest.verify|verify} messages.
             * @param message PolicySetRequest message or plain object to encode
             * @param [writer] Writer to encode to
             * @returns Writer
             */
            public static encode(message: muster.v1.IPolicySetRequest, writer?: $protobuf.Writer): $protobuf.Writer;

            /**
             * Decodes a PolicySetRequest message from the specified reader or buffer.
             * @param reader Reader or buffer to decode from
             * @param [length] Message length if known beforehand
             * @returns PolicySetRequest
             * @throws {Error} If the payload is not a reader or valid buffer
             * @throws {$protobuf.util.ProtocolError} If required fields are missing
             */
            public static decode(reader: ($protobuf.Reader|Uint8Array), length?: number): muster.v1.PolicySetRequest;

            /**
             * Gets the default type url for PolicySetRequest
             * @param [typeUrlPrefix] your custom typeUrlPrefix(default "type.googleapis.com")
             * @returns The default type url
             */
            public static getTypeUrl(typeUrlPrefix?: string): string;
        }

        /** Properties of a ForwardOpenRequest. */
        interface IForwardOpenRequest {

            /** ForwardOpenRequest device */
            device?: (string|null);

            /** ForwardOpenRequest port */
            port?: (number|null);

            /** ForwardOpenRequest localPort */
            localPort?: (number|null);

            /** ForwardOpenRequest window */
            window?: (string|null);
        }

        /** Represents a ForwardOpenRequest. */
        class ForwardOpenRequest implements IForwardOpenRequest {

            /**
             * Constructs a new ForwardOpenRequest.
             * @param [properties] Properties to set
             */
            constructor(properties?: muster.v1.IForwardOpenRequest);

            /** ForwardOpenRequest device. */
            public device: string;

            /** ForwardOpenRequest port. */
            public port: number;

            /** ForwardOpenRequest localPort. */
            public localPort: number;

            /** ForwardOpenRequest window. */
            public window: string;

            /**
             * Creates a new ForwardOpenRequest instance using the specified properties.
             * @param [properties] Properties to set
             * @returns ForwardOpenRequest instance
             */
            public static create(properties?: muster.v1.IForwardOpenRequest): muster.v1.ForwardOpenRequest;

            /**
             * Encodes the specified ForwardOpenRequest message. Does not implicitly {@link muster.v1.ForwardOpenRequest.verify|verify} messages.
             * @param message ForwardOpenRequest message or plain object to encode
             * @param [writer] Writer to encode to
             * @returns Writer
             */
            public static encode(message: muster.v1.IForwardOpenRequest, writer?: $protobuf.Writer): $protobuf.Writer;

            /**
             * Decodes a ForwardOpenRequest message from the specified reader or buffer.
             * @param reader Reader or buffer to decode from
             * @param [length] Message length if known beforehand
             * @returns ForwardOpenRequest
             * @throws {Error} If the payload is not a reader or valid buffer
             * @throws {$protobuf.util.ProtocolError} If required fields are missing
             */
            public static decode(reader: ($protobuf.Reader|Uint8Array), length?: number): muster.v1.ForwardOpenRequest;

            /**
             * Gets the default type url for ForwardOpenRequest
             * @param [typeUrlPrefix] your custom typeUrlPrefix(default "type.googleapis.com")
             * @returns The default type url
             */
            public static getTypeUrl(typeUrlPrefix?: string): string;
        }

        /** Properties of a ForwardOpened. */
        interface IForwardOpened {

            /** ForwardOpened localPort */
            localPort?: (number|null);
        }

        /** Represents a ForwardOpened. */
        class ForwardOpened implements IForwardOpened {

            /**
             * Constructs a new ForwardOpened.
             * @param [properties] Properties to set
             */
            constructor(properties?: muster.v1.IForwardOpened);

            /** ForwardOpened localPort. */
            public localPort: number;

            /**
             * Creates a new ForwardOpened instance using the specified properties.
             * @param [properties] Properties to set
             * @returns ForwardOpened instance
             */
            public static create(properties?: muster.v1.IForwardOpened): muster.v1.ForwardOpened;

            /**
             * Encodes the specified ForwardOpened message. Does not implicitly {@link muster.v1.ForwardOpened.verify|verify} messages.
             * @param message ForwardOpened message or plain object to encode
             * @param [writer] Writer to encode to
             * @returns Writer
             */
            public static encode(message: muster.v1.IForwardOpened, writer?: $protobuf.Writer): $protobuf.Writer;

            /**
             * Decodes a ForwardOpened message from the specified reader or buffer.
             * @param reader Reader or buffer to decode from
             * @param [length] Message length if known beforehand
             * @returns ForwardOpened
             * @throws {Error} If the payload is not a reader or valid buffer
             * @throws {$protobuf.util.ProtocolError} If required fields are missing
             */
            public static decode(reader: ($protobuf.Reader|Uint8Array), length?: number): muster.v1.ForwardOpened;

            /**
             * Gets the default type url for ForwardOpened
             * @param [typeUrlPrefix] your custom typeUrlPrefix(default "type.googleapis.com")
             * @returns The default type url
             */
            public static getTypeUrl(typeUrlPrefix?: string): string;
        }

        /** Properties of a TerminalSessionsRequest. */
        interface ITerminalSessionsRequest {

            /** TerminalSessionsRequest watch */
            watch?: (boolean|null);
        }

        /** Represents a TerminalSessionsRequest. */
        class TerminalSessionsRequest implements ITerminalSessionsRequest {

            /**
             * Constructs a new TerminalSessionsRequest.
             * @param [properties] Properties to set
             */
            constructor(properties?: muster.v1.ITerminalSessionsRequest);

            /** TerminalSessionsRequest watch. */
            public watch: boolean;

            /**
             * Creates a new TerminalSessionsRequest instance using the specified properties.
             * @param [properties] Properties to set
             * @returns TerminalSessionsRequest instance
             */
            public static create(properties?: muster.v1.ITerminalSessionsRequest): muster.v1.TerminalSessionsRequest;

            /**
             * Encodes the specified TerminalSessionsRequest message. Does not implicitly {@link muster.v1.TerminalSessionsRequest.verify|verify} messages.
             * @param message TerminalSessionsRequest message or plain object to encode
             * @param [writer] Writer to encode to
             * @returns Writer
             */
            public static encode(message: muster.v1.ITerminalSessionsRequest, writer?: $protobuf.Writer): $protobuf.Writer;

            /**
             * Decodes a TerminalSessionsRequest message from the specified reader or buffer.
             * @param reader Reader or buffer to decode from
             * @param [length] Message length if known beforehand
             * @returns TerminalSessionsRequest
             * @throws {Error} If the payload is not a reader or valid buffer
             * @throws {$protobuf.util.ProtocolError} If required fields are missing
             */
            public static decode(reader: ($protobuf.Reader|Uint8Array), length?: number): muster.v1.TerminalSessionsRequest;

            /**
             * Gets the default type url for TerminalSessionsRequest
             * @param [typeUrlPrefix] your custom typeUrlPrefix(default "type.googleapis.com")
             * @returns The default type url
             */
            public static getTypeUrl(typeUrlPrefix?: string): string;
        }

        /** Properties of a TerminalSession. */
        interface ITerminalSession {

            /** TerminalSession id */
            id?: (string|null);

            /** TerminalSession title */
            title?: (string|null);

            /** TerminalSession cols */
            cols?: (number|null);

            /** TerminalSession rows */
            rows?: (number|null);

            /** TerminalSession windowId */
            windowId?: (string|null);

            /** TerminalSession tabId */
            tabId?: (string|null);

            /** TerminalSession source */
            source?: (string|null);

            /** TerminalSession deviceId */
            deviceId?: (string|null);

            /** TerminalSession deviceName */
            deviceName?: (string|null);
        }

        /** Represents a TerminalSession. */
        class TerminalSession implements ITerminalSession {

            /**
             * Constructs a new TerminalSession.
             * @param [properties] Properties to set
             */
            constructor(properties?: muster.v1.ITerminalSession);

            /** TerminalSession id. */
            public id: string;

            /** TerminalSession title. */
            public title: string;

            /** TerminalSession cols. */
            public cols: number;

            /** TerminalSession rows. */
            public rows: number;

            /** TerminalSession windowId. */
            public windowId: string;

            /** TerminalSession tabId. */
            public tabId: string;

            /** TerminalSession source. */
            public source: string;

            /** TerminalSession deviceId. */
            public deviceId: string;

            /** TerminalSession deviceName. */
            public deviceName: string;

            /**
             * Creates a new TerminalSession instance using the specified properties.
             * @param [properties] Properties to set
             * @returns TerminalSession instance
             */
            public static create(properties?: muster.v1.ITerminalSession): muster.v1.TerminalSession;

            /**
             * Encodes the specified TerminalSession message. Does not implicitly {@link muster.v1.TerminalSession.verify|verify} messages.
             * @param message TerminalSession message or plain object to encode
             * @param [writer] Writer to encode to
             * @returns Writer
             */
            public static encode(message: muster.v1.ITerminalSession, writer?: $protobuf.Writer): $protobuf.Writer;

            /**
             * Decodes a TerminalSession message from the specified reader or buffer.
             * @param reader Reader or buffer to decode from
             * @param [length] Message length if known beforehand
             * @returns TerminalSession
             * @throws {Error} If the payload is not a reader or valid buffer
             * @throws {$protobuf.util.ProtocolError} If required fields are missing
             */
            public static decode(reader: ($protobuf.Reader|Uint8Array), length?: number): muster.v1.TerminalSession;

            /**
             * Gets the default type url for TerminalSession
             * @param [typeUrlPrefix] your custom typeUrlPrefix(default "type.googleapis.com")
             * @returns The default type url
             */
            public static getTypeUrl(typeUrlPrefix?: string): string;
        }

        /** Properties of a TerminalSource. */
        interface ITerminalSource {

            /** TerminalSource source */
            source?: (string|null);

            /** TerminalSource label */
            label?: (string|null);
        }

        /** Represents a TerminalSource. */
        class TerminalSource implements ITerminalSource {

            /**
             * Constructs a new TerminalSource.
             * @param [properties] Properties to set
             */
            constructor(properties?: muster.v1.ITerminalSource);

            /** TerminalSource source. */
            public source: string;

            /** TerminalSource label. */
            public label: string;

            /**
             * Creates a new TerminalSource instance using the specified properties.
             * @param [properties] Properties to set
             * @returns TerminalSource instance
             */
            public static create(properties?: muster.v1.ITerminalSource): muster.v1.TerminalSource;

            /**
             * Encodes the specified TerminalSource message. Does not implicitly {@link muster.v1.TerminalSource.verify|verify} messages.
             * @param message TerminalSource message or plain object to encode
             * @param [writer] Writer to encode to
             * @returns Writer
             */
            public static encode(message: muster.v1.ITerminalSource, writer?: $protobuf.Writer): $protobuf.Writer;

            /**
             * Decodes a TerminalSource message from the specified reader or buffer.
             * @param reader Reader or buffer to decode from
             * @param [length] Message length if known beforehand
             * @returns TerminalSource
             * @throws {Error} If the payload is not a reader or valid buffer
             * @throws {$protobuf.util.ProtocolError} If required fields are missing
             */
            public static decode(reader: ($protobuf.Reader|Uint8Array), length?: number): muster.v1.TerminalSource;

            /**
             * Gets the default type url for TerminalSource
             * @param [typeUrlPrefix] your custom typeUrlPrefix(default "type.googleapis.com")
             * @returns The default type url
             */
            public static getTypeUrl(typeUrlPrefix?: string): string;
        }

        /** Properties of a TerminalSessionList. */
        interface ITerminalSessionList {

            /** TerminalSessionList sessions */
            sessions?: (muster.v1.ITerminalSession[]|null);

            /** TerminalSessionList sources */
            sources?: (muster.v1.ITerminalSource[]|null);

            /** TerminalSessionList errors */
            errors?: (string[]|null);
        }

        /** Represents a TerminalSessionList. */
        class TerminalSessionList implements ITerminalSessionList {

            /**
             * Constructs a new TerminalSessionList.
             * @param [properties] Properties to set
             */
            constructor(properties?: muster.v1.ITerminalSessionList);

            /** TerminalSessionList sessions. */
            public sessions: muster.v1.ITerminalSession[];

            /** TerminalSessionList sources. */
            public sources: muster.v1.ITerminalSource[];

            /** TerminalSessionList errors. */
            public errors: string[];

            /**
             * Creates a new TerminalSessionList instance using the specified properties.
             * @param [properties] Properties to set
             * @returns TerminalSessionList instance
             */
            public static create(properties?: muster.v1.ITerminalSessionList): muster.v1.TerminalSessionList;

            /**
             * Encodes the specified TerminalSessionList message. Does not implicitly {@link muster.v1.TerminalSessionList.verify|verify} messages.
             * @param message TerminalSessionList message or plain object to encode
             * @param [writer] Writer to encode to
             * @returns Writer
             */
            public static encode(message: muster.v1.ITerminalSessionList, writer?: $protobuf.Writer): $protobuf.Writer;

            /**
             * Decodes a TerminalSessionList message from the specified reader or buffer.
             * @param reader Reader or buffer to decode from
             * @param [length] Message length if known beforehand
             * @returns TerminalSessionList
             * @throws {Error} If the payload is not a reader or valid buffer
             * @throws {$protobuf.util.ProtocolError} If required fields are missing
             */
            public static decode(reader: ($protobuf.Reader|Uint8Array), length?: number): muster.v1.TerminalSessionList;

            /**
             * Gets the default type url for TerminalSessionList
             * @param [typeUrlPrefix] your custom typeUrlPrefix(default "type.googleapis.com")
             * @returns The default type url
             */
            public static getTypeUrl(typeUrlPrefix?: string): string;
        }

        /** Properties of a TerminalAttachRequest. */
        interface ITerminalAttachRequest {

            /** TerminalAttachRequest session */
            session?: (string|null);

            /** TerminalAttachRequest sinceRev */
            sinceRev?: (number|Long|null);
        }

        /** Represents a TerminalAttachRequest. */
        class TerminalAttachRequest implements ITerminalAttachRequest {

            /**
             * Constructs a new TerminalAttachRequest.
             * @param [properties] Properties to set
             */
            constructor(properties?: muster.v1.ITerminalAttachRequest);

            /** TerminalAttachRequest session. */
            public session: string;

            /** TerminalAttachRequest sinceRev. */
            public sinceRev: (number|Long);

            /**
             * Creates a new TerminalAttachRequest instance using the specified properties.
             * @param [properties] Properties to set
             * @returns TerminalAttachRequest instance
             */
            public static create(properties?: muster.v1.ITerminalAttachRequest): muster.v1.TerminalAttachRequest;

            /**
             * Encodes the specified TerminalAttachRequest message. Does not implicitly {@link muster.v1.TerminalAttachRequest.verify|verify} messages.
             * @param message TerminalAttachRequest message or plain object to encode
             * @param [writer] Writer to encode to
             * @returns Writer
             */
            public static encode(message: muster.v1.ITerminalAttachRequest, writer?: $protobuf.Writer): $protobuf.Writer;

            /**
             * Decodes a TerminalAttachRequest message from the specified reader or buffer.
             * @param reader Reader or buffer to decode from
             * @param [length] Message length if known beforehand
             * @returns TerminalAttachRequest
             * @throws {Error} If the payload is not a reader or valid buffer
             * @throws {$protobuf.util.ProtocolError} If required fields are missing
             */
            public static decode(reader: ($protobuf.Reader|Uint8Array), length?: number): muster.v1.TerminalAttachRequest;

            /**
             * Gets the default type url for TerminalAttachRequest
             * @param [typeUrlPrefix] your custom typeUrlPrefix(default "type.googleapis.com")
             * @returns The default type url
             */
            public static getTypeUrl(typeUrlPrefix?: string): string;
        }

        /** Properties of a TerminalLine. */
        interface ITerminalLine {

            /** TerminalLine index */
            index?: (number|null);

            /** TerminalLine text */
            text?: (string|null);

            /** TerminalLine styles */
            styles?: (Uint8Array|null);

            /** TerminalLine cellWidths */
            cellWidths?: (Uint8Array|null);
        }

        /** Represents a TerminalLine. */
        class TerminalLine implements ITerminalLine {

            /**
             * Constructs a new TerminalLine.
             * @param [properties] Properties to set
             */
            constructor(properties?: muster.v1.ITerminalLine);

            /** TerminalLine index. */
            public index: number;

            /** TerminalLine text. */
            public text: string;

            /** TerminalLine styles. */
            public styles: Uint8Array;

            /** TerminalLine cellWidths. */
            public cellWidths: Uint8Array;

            /**
             * Creates a new TerminalLine instance using the specified properties.
             * @param [properties] Properties to set
             * @returns TerminalLine instance
             */
            public static create(properties?: muster.v1.ITerminalLine): muster.v1.TerminalLine;

            /**
             * Encodes the specified TerminalLine message. Does not implicitly {@link muster.v1.TerminalLine.verify|verify} messages.
             * @param message TerminalLine message or plain object to encode
             * @param [writer] Writer to encode to
             * @returns Writer
             */
            public static encode(message: muster.v1.ITerminalLine, writer?: $protobuf.Writer): $protobuf.Writer;

            /**
             * Decodes a TerminalLine message from the specified reader or buffer.
             * @param reader Reader or buffer to decode from
             * @param [length] Message length if known beforehand
             * @returns TerminalLine
             * @throws {Error} If the payload is not a reader or valid buffer
             * @throws {$protobuf.util.ProtocolError} If required fields are missing
             */
            public static decode(reader: ($protobuf.Reader|Uint8Array), length?: number): muster.v1.TerminalLine;

            /**
             * Gets the default type url for TerminalLine
             * @param [typeUrlPrefix] your custom typeUrlPrefix(default "type.googleapis.com")
             * @returns The default type url
             */
            public static getTypeUrl(typeUrlPrefix?: string): string;
        }

        /** Properties of a TerminalFrame. */
        interface ITerminalFrame {

            /** TerminalFrame session */
            session?: (string|null);

            /** TerminalFrame rev */
            rev?: (number|Long|null);

            /** TerminalFrame full */
            full?: (boolean|null);

            /** TerminalFrame cols */
            cols?: (number|null);

            /** TerminalFrame rows */
            rows?: (number|null);

            /** TerminalFrame lines */
            lines?: (muster.v1.ITerminalLine[]|null);

            /** TerminalFrame cursorX */
            cursorX?: (number|null);

            /** TerminalFrame cursorY */
            cursorY?: (number|null);

            /** TerminalFrame ended */
            ended?: (boolean|null);

            /** TerminalFrame desktopAttachCommand */
            desktopAttachCommand?: (string|null);

            /** TerminalFrame iterm2AttachCommand */
            iterm2AttachCommand?: (string|null);

            /** TerminalFrame nativeSources */
            nativeSources?: (muster.v1.ITerminalSource[]|null);

            /** TerminalFrame theme */
            theme?: (muster.v1.ITerminalTheme|null);

            /** TerminalFrame cursorHidden */
            cursorHidden?: (boolean|null);
        }

        /** Represents a TerminalFrame. */
        class TerminalFrame implements ITerminalFrame {

            /**
             * Constructs a new TerminalFrame.
             * @param [properties] Properties to set
             */
            constructor(properties?: muster.v1.ITerminalFrame);

            /** TerminalFrame session. */
            public session: string;

            /** TerminalFrame rev. */
            public rev: (number|Long);

            /** TerminalFrame full. */
            public full: boolean;

            /** TerminalFrame cols. */
            public cols: number;

            /** TerminalFrame rows. */
            public rows: number;

            /** TerminalFrame lines. */
            public lines: muster.v1.ITerminalLine[];

            /** TerminalFrame cursorX. */
            public cursorX: number;

            /** TerminalFrame cursorY. */
            public cursorY: number;

            /** TerminalFrame ended. */
            public ended: boolean;

            /** TerminalFrame desktopAttachCommand. */
            public desktopAttachCommand: string;

            /** TerminalFrame iterm2AttachCommand. */
            public iterm2AttachCommand: string;

            /** TerminalFrame nativeSources. */
            public nativeSources: muster.v1.ITerminalSource[];

            /** TerminalFrame theme. */
            public theme?: (muster.v1.ITerminalTheme|null);

            /** TerminalFrame cursorHidden. */
            public cursorHidden: boolean;

            /**
             * Creates a new TerminalFrame instance using the specified properties.
             * @param [properties] Properties to set
             * @returns TerminalFrame instance
             */
            public static create(properties?: muster.v1.ITerminalFrame): muster.v1.TerminalFrame;

            /**
             * Encodes the specified TerminalFrame message. Does not implicitly {@link muster.v1.TerminalFrame.verify|verify} messages.
             * @param message TerminalFrame message or plain object to encode
             * @param [writer] Writer to encode to
             * @returns Writer
             */
            public static encode(message: muster.v1.ITerminalFrame, writer?: $protobuf.Writer): $protobuf.Writer;

            /**
             * Decodes a TerminalFrame message from the specified reader or buffer.
             * @param reader Reader or buffer to decode from
             * @param [length] Message length if known beforehand
             * @returns TerminalFrame
             * @throws {Error} If the payload is not a reader or valid buffer
             * @throws {$protobuf.util.ProtocolError} If required fields are missing
             */
            public static decode(reader: ($protobuf.Reader|Uint8Array), length?: number): muster.v1.TerminalFrame;

            /**
             * Gets the default type url for TerminalFrame
             * @param [typeUrlPrefix] your custom typeUrlPrefix(default "type.googleapis.com")
             * @returns The default type url
             */
            public static getTypeUrl(typeUrlPrefix?: string): string;
        }

        /** Properties of a TerminalTheme. */
        interface ITerminalTheme {

            /** TerminalTheme foreground */
            foreground?: (number|null);

            /** TerminalTheme background */
            background?: (number|null);

            /** TerminalTheme cursor */
            cursor?: (number|null);

            /** TerminalTheme cursorText */
            cursorText?: (number|null);

            /** TerminalTheme selection */
            selection?: (number|null);

            /** TerminalTheme palette */
            palette?: (number[]|null);

            /** TerminalTheme fontFamily */
            fontFamily?: (string|null);

            /** TerminalTheme fontSize */
            fontSize?: (number|null);

            /** TerminalTheme cursorShape */
            cursorShape?: (string|null);

            /** TerminalTheme cursorBlink */
            cursorBlink?: (boolean|null);

            /** TerminalTheme boldIsBright */
            boldIsBright?: (boolean|null);

            /** TerminalTheme bold */
            bold?: (number|null);
        }

        /** Represents a TerminalTheme. */
        class TerminalTheme implements ITerminalTheme {

            /**
             * Constructs a new TerminalTheme.
             * @param [properties] Properties to set
             */
            constructor(properties?: muster.v1.ITerminalTheme);

            /** TerminalTheme foreground. */
            public foreground: number;

            /** TerminalTheme background. */
            public background: number;

            /** TerminalTheme cursor. */
            public cursor: number;

            /** TerminalTheme cursorText. */
            public cursorText: number;

            /** TerminalTheme selection. */
            public selection: number;

            /** TerminalTheme palette. */
            public palette: number[];

            /** TerminalTheme fontFamily. */
            public fontFamily: string;

            /** TerminalTheme fontSize. */
            public fontSize: number;

            /** TerminalTheme cursorShape. */
            public cursorShape: string;

            /** TerminalTheme cursorBlink. */
            public cursorBlink: boolean;

            /** TerminalTheme boldIsBright. */
            public boldIsBright: boolean;

            /** TerminalTheme bold. */
            public bold: number;

            /**
             * Creates a new TerminalTheme instance using the specified properties.
             * @param [properties] Properties to set
             * @returns TerminalTheme instance
             */
            public static create(properties?: muster.v1.ITerminalTheme): muster.v1.TerminalTheme;

            /**
             * Encodes the specified TerminalTheme message. Does not implicitly {@link muster.v1.TerminalTheme.verify|verify} messages.
             * @param message TerminalTheme message or plain object to encode
             * @param [writer] Writer to encode to
             * @returns Writer
             */
            public static encode(message: muster.v1.ITerminalTheme, writer?: $protobuf.Writer): $protobuf.Writer;

            /**
             * Decodes a TerminalTheme message from the specified reader or buffer.
             * @param reader Reader or buffer to decode from
             * @param [length] Message length if known beforehand
             * @returns TerminalTheme
             * @throws {Error} If the payload is not a reader or valid buffer
             * @throws {$protobuf.util.ProtocolError} If required fields are missing
             */
            public static decode(reader: ($protobuf.Reader|Uint8Array), length?: number): muster.v1.TerminalTheme;

            /**
             * Gets the default type url for TerminalTheme
             * @param [typeUrlPrefix] your custom typeUrlPrefix(default "type.googleapis.com")
             * @returns The default type url
             */
            public static getTypeUrl(typeUrlPrefix?: string): string;
        }

        /** Properties of a TerminalInputRequest. */
        interface ITerminalInputRequest {

            /** TerminalInputRequest opId */
            opId?: (string|null);

            /** TerminalInputRequest session */
            session?: (string|null);

            /** TerminalInputRequest bytes */
            bytes?: (Uint8Array|null);
        }

        /** Represents a TerminalInputRequest. */
        class TerminalInputRequest implements ITerminalInputRequest {

            /**
             * Constructs a new TerminalInputRequest.
             * @param [properties] Properties to set
             */
            constructor(properties?: muster.v1.ITerminalInputRequest);

            /** TerminalInputRequest opId. */
            public opId: string;

            /** TerminalInputRequest session. */
            public session: string;

            /** TerminalInputRequest bytes. */
            public bytes: Uint8Array;

            /**
             * Creates a new TerminalInputRequest instance using the specified properties.
             * @param [properties] Properties to set
             * @returns TerminalInputRequest instance
             */
            public static create(properties?: muster.v1.ITerminalInputRequest): muster.v1.TerminalInputRequest;

            /**
             * Encodes the specified TerminalInputRequest message. Does not implicitly {@link muster.v1.TerminalInputRequest.verify|verify} messages.
             * @param message TerminalInputRequest message or plain object to encode
             * @param [writer] Writer to encode to
             * @returns Writer
             */
            public static encode(message: muster.v1.ITerminalInputRequest, writer?: $protobuf.Writer): $protobuf.Writer;

            /**
             * Decodes a TerminalInputRequest message from the specified reader or buffer.
             * @param reader Reader or buffer to decode from
             * @param [length] Message length if known beforehand
             * @returns TerminalInputRequest
             * @throws {Error} If the payload is not a reader or valid buffer
             * @throws {$protobuf.util.ProtocolError} If required fields are missing
             */
            public static decode(reader: ($protobuf.Reader|Uint8Array), length?: number): muster.v1.TerminalInputRequest;

            /**
             * Gets the default type url for TerminalInputRequest
             * @param [typeUrlPrefix] your custom typeUrlPrefix(default "type.googleapis.com")
             * @returns The default type url
             */
            public static getTypeUrl(typeUrlPrefix?: string): string;
        }

        /** Properties of a TerminalCreateRequest. */
        interface ITerminalCreateRequest {

            /** TerminalCreateRequest profile */
            profile?: (string|null);

            /** TerminalCreateRequest background */
            background?: (boolean|null);

            /** TerminalCreateRequest source */
            source?: (string|null);

            /** TerminalCreateRequest managedSession */
            managedSession?: (string|null);

            /** TerminalCreateRequest opId */
            opId?: (string|null);
        }

        /** Represents a TerminalCreateRequest. */
        class TerminalCreateRequest implements ITerminalCreateRequest {

            /**
             * Constructs a new TerminalCreateRequest.
             * @param [properties] Properties to set
             */
            constructor(properties?: muster.v1.ITerminalCreateRequest);

            /** TerminalCreateRequest profile. */
            public profile: string;

            /** TerminalCreateRequest background. */
            public background: boolean;

            /** TerminalCreateRequest source. */
            public source: string;

            /** TerminalCreateRequest managedSession. */
            public managedSession: string;

            /** TerminalCreateRequest opId. */
            public opId: string;

            /**
             * Creates a new TerminalCreateRequest instance using the specified properties.
             * @param [properties] Properties to set
             * @returns TerminalCreateRequest instance
             */
            public static create(properties?: muster.v1.ITerminalCreateRequest): muster.v1.TerminalCreateRequest;

            /**
             * Encodes the specified TerminalCreateRequest message. Does not implicitly {@link muster.v1.TerminalCreateRequest.verify|verify} messages.
             * @param message TerminalCreateRequest message or plain object to encode
             * @param [writer] Writer to encode to
             * @returns Writer
             */
            public static encode(message: muster.v1.ITerminalCreateRequest, writer?: $protobuf.Writer): $protobuf.Writer;

            /**
             * Decodes a TerminalCreateRequest message from the specified reader or buffer.
             * @param reader Reader or buffer to decode from
             * @param [length] Message length if known beforehand
             * @returns TerminalCreateRequest
             * @throws {Error} If the payload is not a reader or valid buffer
             * @throws {$protobuf.util.ProtocolError} If required fields are missing
             */
            public static decode(reader: ($protobuf.Reader|Uint8Array), length?: number): muster.v1.TerminalCreateRequest;

            /**
             * Gets the default type url for TerminalCreateRequest
             * @param [typeUrlPrefix] your custom typeUrlPrefix(default "type.googleapis.com")
             * @returns The default type url
             */
            public static getTypeUrl(typeUrlPrefix?: string): string;
        }

        /** Properties of a TerminalResizeRequest. */
        interface ITerminalResizeRequest {

            /** TerminalResizeRequest session */
            session?: (string|null);

            /** TerminalResizeRequest cols */
            cols?: (number|null);

            /** TerminalResizeRequest rows */
            rows?: (number|null);
        }

        /** Represents a TerminalResizeRequest. */
        class TerminalResizeRequest implements ITerminalResizeRequest {

            /**
             * Constructs a new TerminalResizeRequest.
             * @param [properties] Properties to set
             */
            constructor(properties?: muster.v1.ITerminalResizeRequest);

            /** TerminalResizeRequest session. */
            public session: string;

            /** TerminalResizeRequest cols. */
            public cols: number;

            /** TerminalResizeRequest rows. */
            public rows: number;

            /**
             * Creates a new TerminalResizeRequest instance using the specified properties.
             * @param [properties] Properties to set
             * @returns TerminalResizeRequest instance
             */
            public static create(properties?: muster.v1.ITerminalResizeRequest): muster.v1.TerminalResizeRequest;

            /**
             * Encodes the specified TerminalResizeRequest message. Does not implicitly {@link muster.v1.TerminalResizeRequest.verify|verify} messages.
             * @param message TerminalResizeRequest message or plain object to encode
             * @param [writer] Writer to encode to
             * @returns Writer
             */
            public static encode(message: muster.v1.ITerminalResizeRequest, writer?: $protobuf.Writer): $protobuf.Writer;

            /**
             * Decodes a TerminalResizeRequest message from the specified reader or buffer.
             * @param reader Reader or buffer to decode from
             * @param [length] Message length if known beforehand
             * @returns TerminalResizeRequest
             * @throws {Error} If the payload is not a reader or valid buffer
             * @throws {$protobuf.util.ProtocolError} If required fields are missing
             */
            public static decode(reader: ($protobuf.Reader|Uint8Array), length?: number): muster.v1.TerminalResizeRequest;

            /**
             * Gets the default type url for TerminalResizeRequest
             * @param [typeUrlPrefix] your custom typeUrlPrefix(default "type.googleapis.com")
             * @returns The default type url
             */
            public static getTypeUrl(typeUrlPrefix?: string): string;
        }

        /** Properties of a TerminalCloseRequest. */
        interface ITerminalCloseRequest {

            /** TerminalCloseRequest session */
            session?: (string|null);
        }

        /** Represents a TerminalCloseRequest. */
        class TerminalCloseRequest implements ITerminalCloseRequest {

            /**
             * Constructs a new TerminalCloseRequest.
             * @param [properties] Properties to set
             */
            constructor(properties?: muster.v1.ITerminalCloseRequest);

            /** TerminalCloseRequest session. */
            public session: string;

            /**
             * Creates a new TerminalCloseRequest instance using the specified properties.
             * @param [properties] Properties to set
             * @returns TerminalCloseRequest instance
             */
            public static create(properties?: muster.v1.ITerminalCloseRequest): muster.v1.TerminalCloseRequest;

            /**
             * Encodes the specified TerminalCloseRequest message. Does not implicitly {@link muster.v1.TerminalCloseRequest.verify|verify} messages.
             * @param message TerminalCloseRequest message or plain object to encode
             * @param [writer] Writer to encode to
             * @returns Writer
             */
            public static encode(message: muster.v1.ITerminalCloseRequest, writer?: $protobuf.Writer): $protobuf.Writer;

            /**
             * Decodes a TerminalCloseRequest message from the specified reader or buffer.
             * @param reader Reader or buffer to decode from
             * @param [length] Message length if known beforehand
             * @returns TerminalCloseRequest
             * @throws {Error} If the payload is not a reader or valid buffer
             * @throws {$protobuf.util.ProtocolError} If required fields are missing
             */
            public static decode(reader: ($protobuf.Reader|Uint8Array), length?: number): muster.v1.TerminalCloseRequest;

            /**
             * Gets the default type url for TerminalCloseRequest
             * @param [typeUrlPrefix] your custom typeUrlPrefix(default "type.googleapis.com")
             * @returns The default type url
             */
            public static getTypeUrl(typeUrlPrefix?: string): string;
        }

        /** Properties of a TerminalHistoryRequest. */
        interface ITerminalHistoryRequest {

            /** TerminalHistoryRequest session */
            session?: (string|null);

            /** TerminalHistoryRequest lines */
            lines?: (number|null);
        }

        /** Represents a TerminalHistoryRequest. */
        class TerminalHistoryRequest implements ITerminalHistoryRequest {

            /**
             * Constructs a new TerminalHistoryRequest.
             * @param [properties] Properties to set
             */
            constructor(properties?: muster.v1.ITerminalHistoryRequest);

            /** TerminalHistoryRequest session. */
            public session: string;

            /** TerminalHistoryRequest lines. */
            public lines: number;

            /**
             * Creates a new TerminalHistoryRequest instance using the specified properties.
             * @param [properties] Properties to set
             * @returns TerminalHistoryRequest instance
             */
            public static create(properties?: muster.v1.ITerminalHistoryRequest): muster.v1.TerminalHistoryRequest;

            /**
             * Encodes the specified TerminalHistoryRequest message. Does not implicitly {@link muster.v1.TerminalHistoryRequest.verify|verify} messages.
             * @param message TerminalHistoryRequest message or plain object to encode
             * @param [writer] Writer to encode to
             * @returns Writer
             */
            public static encode(message: muster.v1.ITerminalHistoryRequest, writer?: $protobuf.Writer): $protobuf.Writer;

            /**
             * Decodes a TerminalHistoryRequest message from the specified reader or buffer.
             * @param reader Reader or buffer to decode from
             * @param [length] Message length if known beforehand
             * @returns TerminalHistoryRequest
             * @throws {Error} If the payload is not a reader or valid buffer
             * @throws {$protobuf.util.ProtocolError} If required fields are missing
             */
            public static decode(reader: ($protobuf.Reader|Uint8Array), length?: number): muster.v1.TerminalHistoryRequest;

            /**
             * Gets the default type url for TerminalHistoryRequest
             * @param [typeUrlPrefix] your custom typeUrlPrefix(default "type.googleapis.com")
             * @returns The default type url
             */
            public static getTypeUrl(typeUrlPrefix?: string): string;
        }

        /** Properties of a TerminalLines. */
        interface ITerminalLines {

            /** TerminalLines lines */
            lines?: (muster.v1.ITerminalLine[]|null);
        }

        /** Represents a TerminalLines. */
        class TerminalLines implements ITerminalLines {

            /**
             * Constructs a new TerminalLines.
             * @param [properties] Properties to set
             */
            constructor(properties?: muster.v1.ITerminalLines);

            /** TerminalLines lines. */
            public lines: muster.v1.ITerminalLine[];

            /**
             * Creates a new TerminalLines instance using the specified properties.
             * @param [properties] Properties to set
             * @returns TerminalLines instance
             */
            public static create(properties?: muster.v1.ITerminalLines): muster.v1.TerminalLines;

            /**
             * Encodes the specified TerminalLines message. Does not implicitly {@link muster.v1.TerminalLines.verify|verify} messages.
             * @param message TerminalLines message or plain object to encode
             * @param [writer] Writer to encode to
             * @returns Writer
             */
            public static encode(message: muster.v1.ITerminalLines, writer?: $protobuf.Writer): $protobuf.Writer;

            /**
             * Decodes a TerminalLines message from the specified reader or buffer.
             * @param reader Reader or buffer to decode from
             * @param [length] Message length if known beforehand
             * @returns TerminalLines
             * @throws {Error} If the payload is not a reader or valid buffer
             * @throws {$protobuf.util.ProtocolError} If required fields are missing
             */
            public static decode(reader: ($protobuf.Reader|Uint8Array), length?: number): muster.v1.TerminalLines;

            /**
             * Gets the default type url for TerminalLines
             * @param [typeUrlPrefix] your custom typeUrlPrefix(default "type.googleapis.com")
             * @returns The default type url
             */
            public static getTypeUrl(typeUrlPrefix?: string): string;
        }

        /** Properties of an AgentSession. */
        interface IAgentSession {

            /** AgentSession id */
            id?: (string|null);

            /** AgentSession provider */
            provider?: (string|null);

            /** AgentSession title */
            title?: (string|null);

            /** AgentSession cwd */
            cwd?: (string|null);

            /** AgentSession state */
            state?: (string|null);

            /** AgentSession updatedUnix */
            updatedUnix?: (number|Long|null);

            /** AgentSession messageCount */
            messageCount?: (number|null);

            /** AgentSession controller */
            controller?: (string|null);

            /** AgentSession archived */
            archived?: (boolean|null);

            /** AgentSession deviceId */
            deviceId?: (string|null);

            /** AgentSession deviceName */
            deviceName?: (string|null);

            /** AgentSession processState */
            processState?: (string|null);

            /** AgentSession mode */
            mode?: (string|null);

            /** AgentSession parentSessionId */
            parentSessionId?: (string|null);

            /** AgentSession subagents */
            subagents?: (muster.v1.IAgentSession[]|null);

            /** AgentSession readOnly */
            readOnly?: (boolean|null);

            /** AgentSession transcriptNotice */
            transcriptNotice?: (string|null);

            /** AgentSession composerSuggestion */
            composerSuggestion?: (string|null);

            /** AgentSession descendantActivity */
            descendantActivity?: (string|null);

            /** AgentSession relationship */
            relationship?: (string|null);

            /** AgentSession sectionId */
            sectionId?: (string|null);

            /** AgentSession sectionPosition */
            sectionPosition?: (number|Long|null);

            /** AgentSession parentTitle */
            parentTitle?: (string|null);

            /** AgentSession pinned */
            pinned?: (boolean|null);

            /** AgentSession searchSnippet */
            searchSnippet?: (string|null);

            /** AgentSession subsessions */
            subsessions?: (muster.v1.IAgentSession[]|null);

            /** AgentSession launch */
            launch?: (string|null);

            /** AgentSession musterArchivable */
            musterArchivable?: (boolean|null);

            /** AgentSession lastTurnOutcome */
            lastTurnOutcome?: (string|null);

            /** AgentSession lastTurnUnix */
            lastTurnUnix?: (number|Long|null);
        }

        /** Represents an AgentSession. */
        class AgentSession implements IAgentSession {

            /**
             * Constructs a new AgentSession.
             * @param [properties] Properties to set
             */
            constructor(properties?: muster.v1.IAgentSession);

            /** AgentSession id. */
            public id: string;

            /** AgentSession provider. */
            public provider: string;

            /** AgentSession title. */
            public title: string;

            /** AgentSession cwd. */
            public cwd: string;

            /** AgentSession state. */
            public state: string;

            /** AgentSession updatedUnix. */
            public updatedUnix: (number|Long);

            /** AgentSession messageCount. */
            public messageCount: number;

            /** AgentSession controller. */
            public controller: string;

            /** AgentSession archived. */
            public archived: boolean;

            /** AgentSession deviceId. */
            public deviceId: string;

            /** AgentSession deviceName. */
            public deviceName: string;

            /** AgentSession processState. */
            public processState: string;

            /** AgentSession mode. */
            public mode: string;

            /** AgentSession parentSessionId. */
            public parentSessionId: string;

            /** AgentSession subagents. */
            public subagents: muster.v1.IAgentSession[];

            /** AgentSession readOnly. */
            public readOnly: boolean;

            /** AgentSession transcriptNotice. */
            public transcriptNotice: string;

            /** AgentSession composerSuggestion. */
            public composerSuggestion: string;

            /** AgentSession descendantActivity. */
            public descendantActivity: string;

            /** AgentSession relationship. */
            public relationship: string;

            /** AgentSession sectionId. */
            public sectionId: string;

            /** AgentSession sectionPosition. */
            public sectionPosition: (number|Long);

            /** AgentSession parentTitle. */
            public parentTitle: string;

            /** AgentSession pinned. */
            public pinned: boolean;

            /** AgentSession searchSnippet. */
            public searchSnippet: string;

            /** AgentSession subsessions. */
            public subsessions: muster.v1.IAgentSession[];

            /** AgentSession launch. */
            public launch: string;

            /** AgentSession musterArchivable. */
            public musterArchivable: boolean;

            /** AgentSession lastTurnOutcome. */
            public lastTurnOutcome: string;

            /** AgentSession lastTurnUnix. */
            public lastTurnUnix: (number|Long);

            /**
             * Creates a new AgentSession instance using the specified properties.
             * @param [properties] Properties to set
             * @returns AgentSession instance
             */
            public static create(properties?: muster.v1.IAgentSession): muster.v1.AgentSession;

            /**
             * Encodes the specified AgentSession message. Does not implicitly {@link muster.v1.AgentSession.verify|verify} messages.
             * @param message AgentSession message or plain object to encode
             * @param [writer] Writer to encode to
             * @returns Writer
             */
            public static encode(message: muster.v1.IAgentSession, writer?: $protobuf.Writer): $protobuf.Writer;

            /**
             * Decodes an AgentSession message from the specified reader or buffer.
             * @param reader Reader or buffer to decode from
             * @param [length] Message length if known beforehand
             * @returns AgentSession
             * @throws {Error} If the payload is not a reader or valid buffer
             * @throws {$protobuf.util.ProtocolError} If required fields are missing
             */
            public static decode(reader: ($protobuf.Reader|Uint8Array), length?: number): muster.v1.AgentSession;

            /**
             * Gets the default type url for AgentSession
             * @param [typeUrlPrefix] your custom typeUrlPrefix(default "type.googleapis.com")
             * @returns The default type url
             */
            public static getTypeUrl(typeUrlPrefix?: string): string;
        }

        /** Properties of an AgentSection. */
        interface IAgentSection {

            /** AgentSection kind */
            kind?: (string|null);

            /** AgentSection id */
            id?: (string|null);

            /** AgentSection provider */
            provider?: (string|null);

            /** AgentSection title */
            title?: (string|null);

            /** AgentSection position */
            position?: (number|Long|null);

            /** AgentSection collapsed */
            collapsed?: (boolean|null);

            /** AgentSection deviceId */
            deviceId?: (string|null);

            /** AgentSection deviceName */
            deviceName?: (string|null);
        }

        /** Represents an AgentSection. */
        class AgentSection implements IAgentSection {

            /**
             * Constructs a new AgentSection.
             * @param [properties] Properties to set
             */
            constructor(properties?: muster.v1.IAgentSection);

            /** AgentSection kind. */
            public kind: string;

            /** AgentSection id. */
            public id: string;

            /** AgentSection provider. */
            public provider: string;

            /** AgentSection title. */
            public title: string;

            /** AgentSection position. */
            public position: (number|Long);

            /** AgentSection collapsed. */
            public collapsed: boolean;

            /** AgentSection deviceId. */
            public deviceId: string;

            /** AgentSection deviceName. */
            public deviceName: string;

            /**
             * Creates a new AgentSection instance using the specified properties.
             * @param [properties] Properties to set
             * @returns AgentSection instance
             */
            public static create(properties?: muster.v1.IAgentSection): muster.v1.AgentSection;

            /**
             * Encodes the specified AgentSection message. Does not implicitly {@link muster.v1.AgentSection.verify|verify} messages.
             * @param message AgentSection message or plain object to encode
             * @param [writer] Writer to encode to
             * @returns Writer
             */
            public static encode(message: muster.v1.IAgentSection, writer?: $protobuf.Writer): $protobuf.Writer;

            /**
             * Decodes an AgentSection message from the specified reader or buffer.
             * @param reader Reader or buffer to decode from
             * @param [length] Message length if known beforehand
             * @returns AgentSection
             * @throws {Error} If the payload is not a reader or valid buffer
             * @throws {$protobuf.util.ProtocolError} If required fields are missing
             */
            public static decode(reader: ($protobuf.Reader|Uint8Array), length?: number): muster.v1.AgentSection;

            /**
             * Gets the default type url for AgentSection
             * @param [typeUrlPrefix] your custom typeUrlPrefix(default "type.googleapis.com")
             * @returns The default type url
             */
            public static getTypeUrl(typeUrlPrefix?: string): string;
        }

        /** Properties of an AgentOrganizeRequest. */
        interface IAgentOrganizeRequest {

            /** AgentOrganizeRequest opId */
            opId?: (string|null);

            /** AgentOrganizeRequest session */
            session?: (string|null);

            /** AgentOrganizeRequest action */
            action?: (muster.v1.AgentOrganizeRequest.Action|null);

            /** AgentOrganizeRequest sectionId */
            sectionId?: (string|null);

            /** AgentOrganizeRequest name */
            name?: (string|null);
        }

        /** Represents an AgentOrganizeRequest. */
        class AgentOrganizeRequest implements IAgentOrganizeRequest {

            /**
             * Constructs a new AgentOrganizeRequest.
             * @param [properties] Properties to set
             */
            constructor(properties?: muster.v1.IAgentOrganizeRequest);

            /** AgentOrganizeRequest opId. */
            public opId: string;

            /** AgentOrganizeRequest session. */
            public session: string;

            /** AgentOrganizeRequest action. */
            public action: muster.v1.AgentOrganizeRequest.Action;

            /** AgentOrganizeRequest sectionId. */
            public sectionId: string;

            /** AgentOrganizeRequest name. */
            public name: string;

            /**
             * Creates a new AgentOrganizeRequest instance using the specified properties.
             * @param [properties] Properties to set
             * @returns AgentOrganizeRequest instance
             */
            public static create(properties?: muster.v1.IAgentOrganizeRequest): muster.v1.AgentOrganizeRequest;

            /**
             * Encodes the specified AgentOrganizeRequest message. Does not implicitly {@link muster.v1.AgentOrganizeRequest.verify|verify} messages.
             * @param message AgentOrganizeRequest message or plain object to encode
             * @param [writer] Writer to encode to
             * @returns Writer
             */
            public static encode(message: muster.v1.IAgentOrganizeRequest, writer?: $protobuf.Writer): $protobuf.Writer;

            /**
             * Decodes an AgentOrganizeRequest message from the specified reader or buffer.
             * @param reader Reader or buffer to decode from
             * @param [length] Message length if known beforehand
             * @returns AgentOrganizeRequest
             * @throws {Error} If the payload is not a reader or valid buffer
             * @throws {$protobuf.util.ProtocolError} If required fields are missing
             */
            public static decode(reader: ($protobuf.Reader|Uint8Array), length?: number): muster.v1.AgentOrganizeRequest;

            /**
             * Gets the default type url for AgentOrganizeRequest
             * @param [typeUrlPrefix] your custom typeUrlPrefix(default "type.googleapis.com")
             * @returns The default type url
             */
            public static getTypeUrl(typeUrlPrefix?: string): string;
        }

        namespace AgentOrganizeRequest {

            /** Action enum. */
            enum Action {
                PIN = 0,
                UNPIN = 1,
                MOVE = 2,
                REMOVE = 3,
                CREATE_SECTION = 4,
                DELETE_SECTION = 5,
                ARCHIVE = 6
            }
        }

        /** Properties of an AgentListRequest. */
        interface IAgentListRequest {

            /** AgentListRequest providerPages */
            providerPages?: (boolean|null);

            /** AgentListRequest grouped */
            grouped?: (boolean|null);

            /** AgentListRequest groupKey */
            groupKey?: (string|null);

            /** AgentListRequest groupCursor */
            groupCursor?: (string|null);

            /** AgentListRequest searchCursor */
            searchCursor?: (string|null);

            /** AgentListRequest query */
            query?: (string|null);

            /** AgentListRequest limit */
            limit?: (number|null);

            /** AgentListRequest provider */
            provider?: (string|null);
        }

        /** Represents an AgentListRequest. */
        class AgentListRequest implements IAgentListRequest {

            /**
             * Constructs a new AgentListRequest.
             * @param [properties] Properties to set
             */
            constructor(properties?: muster.v1.IAgentListRequest);

            /** AgentListRequest providerPages. */
            public providerPages: boolean;

            /** AgentListRequest grouped. */
            public grouped: boolean;

            /** AgentListRequest groupKey. */
            public groupKey: string;

            /** AgentListRequest groupCursor. */
            public groupCursor: string;

            /** AgentListRequest searchCursor. */
            public searchCursor: string;

            /** AgentListRequest query. */
            public query: string;

            /** AgentListRequest limit. */
            public limit: number;

            /** AgentListRequest provider. */
            public provider: string;

            /**
             * Creates a new AgentListRequest instance using the specified properties.
             * @param [properties] Properties to set
             * @returns AgentListRequest instance
             */
            public static create(properties?: muster.v1.IAgentListRequest): muster.v1.AgentListRequest;

            /**
             * Encodes the specified AgentListRequest message. Does not implicitly {@link muster.v1.AgentListRequest.verify|verify} messages.
             * @param message AgentListRequest message or plain object to encode
             * @param [writer] Writer to encode to
             * @returns Writer
             */
            public static encode(message: muster.v1.IAgentListRequest, writer?: $protobuf.Writer): $protobuf.Writer;

            /**
             * Decodes an AgentListRequest message from the specified reader or buffer.
             * @param reader Reader or buffer to decode from
             * @param [length] Message length if known beforehand
             * @returns AgentListRequest
             * @throws {Error} If the payload is not a reader or valid buffer
             * @throws {$protobuf.util.ProtocolError} If required fields are missing
             */
            public static decode(reader: ($protobuf.Reader|Uint8Array), length?: number): muster.v1.AgentListRequest;

            /**
             * Gets the default type url for AgentListRequest
             * @param [typeUrlPrefix] your custom typeUrlPrefix(default "type.googleapis.com")
             * @returns The default type url
             */
            public static getTypeUrl(typeUrlPrefix?: string): string;
        }

        /** Properties of an AgentSessionPage. */
        interface IAgentSessionPage {

            /** AgentSessionPage sessions */
            sessions?: (muster.v1.IAgentSession[]|null);

            /** AgentSessionPage sections */
            sections?: (muster.v1.IAgentSection[]|null);

            /** AgentSessionPage notice */
            notice?: (string|null);

            /** AgentSessionPage groups */
            groups?: (muster.v1.IAgentCatalogGroup[]|null);

            /** AgentSessionPage nextCursor */
            nextCursor?: (string|null);

            /** AgentSessionPage query */
            query?: (string|null);
        }

        /** Represents an AgentSessionPage. */
        class AgentSessionPage implements IAgentSessionPage {

            /**
             * Constructs a new AgentSessionPage.
             * @param [properties] Properties to set
             */
            constructor(properties?: muster.v1.IAgentSessionPage);

            /** AgentSessionPage sessions. */
            public sessions: muster.v1.IAgentSession[];

            /** AgentSessionPage sections. */
            public sections: muster.v1.IAgentSection[];

            /** AgentSessionPage notice. */
            public notice: string;

            /** AgentSessionPage groups. */
            public groups: muster.v1.IAgentCatalogGroup[];

            /** AgentSessionPage nextCursor. */
            public nextCursor: string;

            /** AgentSessionPage query. */
            public query: string;

            /**
             * Creates a new AgentSessionPage instance using the specified properties.
             * @param [properties] Properties to set
             * @returns AgentSessionPage instance
             */
            public static create(properties?: muster.v1.IAgentSessionPage): muster.v1.AgentSessionPage;

            /**
             * Encodes the specified AgentSessionPage message. Does not implicitly {@link muster.v1.AgentSessionPage.verify|verify} messages.
             * @param message AgentSessionPage message or plain object to encode
             * @param [writer] Writer to encode to
             * @returns Writer
             */
            public static encode(message: muster.v1.IAgentSessionPage, writer?: $protobuf.Writer): $protobuf.Writer;

            /**
             * Decodes an AgentSessionPage message from the specified reader or buffer.
             * @param reader Reader or buffer to decode from
             * @param [length] Message length if known beforehand
             * @returns AgentSessionPage
             * @throws {Error} If the payload is not a reader or valid buffer
             * @throws {$protobuf.util.ProtocolError} If required fields are missing
             */
            public static decode(reader: ($protobuf.Reader|Uint8Array), length?: number): muster.v1.AgentSessionPage;

            /**
             * Gets the default type url for AgentSessionPage
             * @param [typeUrlPrefix] your custom typeUrlPrefix(default "type.googleapis.com")
             * @returns The default type url
             */
            public static getTypeUrl(typeUrlPrefix?: string): string;
        }

        /** Properties of an AgentCatalogGroup. */
        interface IAgentCatalogGroup {

            /** AgentCatalogGroup key */
            key?: (string|null);

            /** AgentCatalogGroup kind */
            kind?: (string|null);

            /** AgentCatalogGroup title */
            title?: (string|null);

            /** AgentCatalogGroup provider */
            provider?: (string|null);

            /** AgentCatalogGroup sectionId */
            sectionId?: (string|null);

            /** AgentCatalogGroup count */
            count?: (number|null);

            /** AgentCatalogGroup nextCursor */
            nextCursor?: (string|null);

            /** AgentCatalogGroup deviceId */
            deviceId?: (string|null);

            /** AgentCatalogGroup pinnedCount */
            pinnedCount?: (number|null);
        }

        /** Represents an AgentCatalogGroup. */
        class AgentCatalogGroup implements IAgentCatalogGroup {

            /**
             * Constructs a new AgentCatalogGroup.
             * @param [properties] Properties to set
             */
            constructor(properties?: muster.v1.IAgentCatalogGroup);

            /** AgentCatalogGroup key. */
            public key: string;

            /** AgentCatalogGroup kind. */
            public kind: string;

            /** AgentCatalogGroup title. */
            public title: string;

            /** AgentCatalogGroup provider. */
            public provider: string;

            /** AgentCatalogGroup sectionId. */
            public sectionId: string;

            /** AgentCatalogGroup count. */
            public count: number;

            /** AgentCatalogGroup nextCursor. */
            public nextCursor: string;

            /** AgentCatalogGroup deviceId. */
            public deviceId: string;

            /** AgentCatalogGroup pinnedCount. */
            public pinnedCount: number;

            /**
             * Creates a new AgentCatalogGroup instance using the specified properties.
             * @param [properties] Properties to set
             * @returns AgentCatalogGroup instance
             */
            public static create(properties?: muster.v1.IAgentCatalogGroup): muster.v1.AgentCatalogGroup;

            /**
             * Encodes the specified AgentCatalogGroup message. Does not implicitly {@link muster.v1.AgentCatalogGroup.verify|verify} messages.
             * @param message AgentCatalogGroup message or plain object to encode
             * @param [writer] Writer to encode to
             * @returns Writer
             */
            public static encode(message: muster.v1.IAgentCatalogGroup, writer?: $protobuf.Writer): $protobuf.Writer;

            /**
             * Decodes an AgentCatalogGroup message from the specified reader or buffer.
             * @param reader Reader or buffer to decode from
             * @param [length] Message length if known beforehand
             * @returns AgentCatalogGroup
             * @throws {Error} If the payload is not a reader or valid buffer
             * @throws {$protobuf.util.ProtocolError} If required fields are missing
             */
            public static decode(reader: ($protobuf.Reader|Uint8Array), length?: number): muster.v1.AgentCatalogGroup;

            /**
             * Gets the default type url for AgentCatalogGroup
             * @param [typeUrlPrefix] your custom typeUrlPrefix(default "type.googleapis.com")
             * @returns The default type url
             */
            public static getTypeUrl(typeUrlPrefix?: string): string;
        }

        /** Properties of an AgentWatchRequest. */
        interface IAgentWatchRequest {

            /** AgentWatchRequest providerPages */
            providerPages?: (boolean|null);

            /** AgentWatchRequest diagnosticId */
            diagnosticId?: (string|null);

            /** AgentWatchRequest grouped */
            grouped?: (boolean|null);

            /** AgentWatchRequest visibleSessions */
            visibleSessions?: (string[]|null);

            /** AgentWatchRequest session */
            session?: (string|null);

            /** AgentWatchRequest catalogOnly */
            catalogOnly?: (boolean|null);

            /** AgentWatchRequest limit */
            limit?: (number|null);
        }

        /** Represents an AgentWatchRequest. */
        class AgentWatchRequest implements IAgentWatchRequest {

            /**
             * Constructs a new AgentWatchRequest.
             * @param [properties] Properties to set
             */
            constructor(properties?: muster.v1.IAgentWatchRequest);

            /** AgentWatchRequest providerPages. */
            public providerPages: boolean;

            /** AgentWatchRequest diagnosticId. */
            public diagnosticId: string;

            /** AgentWatchRequest grouped. */
            public grouped: boolean;

            /** AgentWatchRequest visibleSessions. */
            public visibleSessions: string[];

            /** AgentWatchRequest session. */
            public session: string;

            /** AgentWatchRequest catalogOnly. */
            public catalogOnly: boolean;

            /** AgentWatchRequest limit. */
            public limit: number;

            /**
             * Creates a new AgentWatchRequest instance using the specified properties.
             * @param [properties] Properties to set
             * @returns AgentWatchRequest instance
             */
            public static create(properties?: muster.v1.IAgentWatchRequest): muster.v1.AgentWatchRequest;

            /**
             * Encodes the specified AgentWatchRequest message. Does not implicitly {@link muster.v1.AgentWatchRequest.verify|verify} messages.
             * @param message AgentWatchRequest message or plain object to encode
             * @param [writer] Writer to encode to
             * @returns Writer
             */
            public static encode(message: muster.v1.IAgentWatchRequest, writer?: $protobuf.Writer): $protobuf.Writer;

            /**
             * Decodes an AgentWatchRequest message from the specified reader or buffer.
             * @param reader Reader or buffer to decode from
             * @param [length] Message length if known beforehand
             * @returns AgentWatchRequest
             * @throws {Error} If the payload is not a reader or valid buffer
             * @throws {$protobuf.util.ProtocolError} If required fields are missing
             */
            public static decode(reader: ($protobuf.Reader|Uint8Array), length?: number): muster.v1.AgentWatchRequest;

            /**
             * Gets the default type url for AgentWatchRequest
             * @param [typeUrlPrefix] your custom typeUrlPrefix(default "type.googleapis.com")
             * @returns The default type url
             */
            public static getTypeUrl(typeUrlPrefix?: string): string;
        }

        /** Properties of an AgentMessage. */
        interface IAgentMessage {

            /** AgentMessage id */
            id?: (string|null);

            /** AgentMessage role */
            role?: (string|null);

            /** AgentMessage text */
            text?: (string|null);

            /** AgentMessage tsUnix */
            tsUnix?: (number|Long|null);

            /** AgentMessage kind */
            kind?: (string|null);

            /** AgentMessage usage */
            usage?: (muster.v1.ITurnUsage|null);

            /** AgentMessage phase */
            phase?: (string|null);

            /** AgentMessage toolName */
            toolName?: (string|null);

            /** AgentMessage toolCallId */
            toolCallId?: (string|null);

            /** AgentMessage toolStatus */
            toolStatus?: (string|null);

            /** AgentMessage questions */
            questions?: (muster.v1.IInteractionQuestion[]|null);

            /** AgentMessage previewJpegs */
            previewJpegs?: (Uint8Array[]|null);

            /** AgentMessage work */
            work?: (muster.v1.IAgentWorkSpan|null);
        }

        /** Represents an AgentMessage. */
        class AgentMessage implements IAgentMessage {

            /**
             * Constructs a new AgentMessage.
             * @param [properties] Properties to set
             */
            constructor(properties?: muster.v1.IAgentMessage);

            /** AgentMessage id. */
            public id: string;

            /** AgentMessage role. */
            public role: string;

            /** AgentMessage text. */
            public text: string;

            /** AgentMessage tsUnix. */
            public tsUnix: (number|Long);

            /** AgentMessage kind. */
            public kind: string;

            /** AgentMessage usage. */
            public usage?: (muster.v1.ITurnUsage|null);

            /** AgentMessage phase. */
            public phase: string;

            /** AgentMessage toolName. */
            public toolName: string;

            /** AgentMessage toolCallId. */
            public toolCallId: string;

            /** AgentMessage toolStatus. */
            public toolStatus: string;

            /** AgentMessage questions. */
            public questions: muster.v1.IInteractionQuestion[];

            /** AgentMessage previewJpegs. */
            public previewJpegs: Uint8Array[];

            /** AgentMessage work. */
            public work?: (muster.v1.IAgentWorkSpan|null);

            /**
             * Creates a new AgentMessage instance using the specified properties.
             * @param [properties] Properties to set
             * @returns AgentMessage instance
             */
            public static create(properties?: muster.v1.IAgentMessage): muster.v1.AgentMessage;

            /**
             * Encodes the specified AgentMessage message. Does not implicitly {@link muster.v1.AgentMessage.verify|verify} messages.
             * @param message AgentMessage message or plain object to encode
             * @param [writer] Writer to encode to
             * @returns Writer
             */
            public static encode(message: muster.v1.IAgentMessage, writer?: $protobuf.Writer): $protobuf.Writer;

            /**
             * Decodes an AgentMessage message from the specified reader or buffer.
             * @param reader Reader or buffer to decode from
             * @param [length] Message length if known beforehand
             * @returns AgentMessage
             * @throws {Error} If the payload is not a reader or valid buffer
             * @throws {$protobuf.util.ProtocolError} If required fields are missing
             */
            public static decode(reader: ($protobuf.Reader|Uint8Array), length?: number): muster.v1.AgentMessage;

            /**
             * Gets the default type url for AgentMessage
             * @param [typeUrlPrefix] your custom typeUrlPrefix(default "type.googleapis.com")
             * @returns The default type url
             */
            public static getTypeUrl(typeUrlPrefix?: string): string;
        }

        /** Properties of an AgentWorkSpan. */
        interface IAgentWorkSpan {

            /** AgentWorkSpan firstId */
            firstId?: (string|null);

            /** AgentWorkSpan lastId */
            lastId?: (string|null);

            /** AgentWorkSpan count */
            count?: (number|null);

            /** AgentWorkSpan hash */
            hash?: (Uint8Array|null);

            /** AgentWorkSpan firstIsTool */
            firstIsTool?: (boolean|null);

            /** AgentWorkSpan endUnix */
            endUnix?: (number|Long|null);
        }

        /** Represents an AgentWorkSpan. */
        class AgentWorkSpan implements IAgentWorkSpan {

            /**
             * Constructs a new AgentWorkSpan.
             * @param [properties] Properties to set
             */
            constructor(properties?: muster.v1.IAgentWorkSpan);

            /** AgentWorkSpan firstId. */
            public firstId: string;

            /** AgentWorkSpan lastId. */
            public lastId: string;

            /** AgentWorkSpan count. */
            public count: number;

            /** AgentWorkSpan hash. */
            public hash: Uint8Array;

            /** AgentWorkSpan firstIsTool. */
            public firstIsTool: boolean;

            /** AgentWorkSpan endUnix. */
            public endUnix: (number|Long);

            /**
             * Creates a new AgentWorkSpan instance using the specified properties.
             * @param [properties] Properties to set
             * @returns AgentWorkSpan instance
             */
            public static create(properties?: muster.v1.IAgentWorkSpan): muster.v1.AgentWorkSpan;

            /**
             * Encodes the specified AgentWorkSpan message. Does not implicitly {@link muster.v1.AgentWorkSpan.verify|verify} messages.
             * @param message AgentWorkSpan message or plain object to encode
             * @param [writer] Writer to encode to
             * @returns Writer
             */
            public static encode(message: muster.v1.IAgentWorkSpan, writer?: $protobuf.Writer): $protobuf.Writer;

            /**
             * Decodes an AgentWorkSpan message from the specified reader or buffer.
             * @param reader Reader or buffer to decode from
             * @param [length] Message length if known beforehand
             * @returns AgentWorkSpan
             * @throws {Error} If the payload is not a reader or valid buffer
             * @throws {$protobuf.util.ProtocolError} If required fields are missing
             */
            public static decode(reader: ($protobuf.Reader|Uint8Array), length?: number): muster.v1.AgentWorkSpan;

            /**
             * Gets the default type url for AgentWorkSpan
             * @param [typeUrlPrefix] your custom typeUrlPrefix(default "type.googleapis.com")
             * @returns The default type url
             */
            public static getTypeUrl(typeUrlPrefix?: string): string;
        }

        /** Properties of a TurnUsage. */
        interface ITurnUsage {

            /** TurnUsage model */
            model?: (string|null);

            /** TurnUsage inputTokens */
            inputTokens?: (number|Long|null);

            /** TurnUsage outputTokens */
            outputTokens?: (number|Long|null);

            /** TurnUsage cacheReadTokens */
            cacheReadTokens?: (number|Long|null);

            /** TurnUsage cacheWriteTokens */
            cacheWriteTokens?: (number|Long|null);

            /** TurnUsage tokensKnown */
            tokensKnown?: (boolean|null);

            /** TurnUsage cacheHitPercent */
            cacheHitPercent?: (number|null);

            /** TurnUsage costKnown */
            costKnown?: (boolean|null);

            /** TurnUsage costUsd */
            costUsd?: (number|null);

            /** TurnUsage costSource */
            costSource?: (string|null);

            /** TurnUsage pricingDate */
            pricingDate?: (string|null);

            /** TurnUsage changes */
            changes?: (muster.v1.ITurnFileChange[]|null);

            /** TurnUsage changesIncomplete */
            changesIncomplete?: (boolean|null);

            /** TurnUsage cacheHitKnown */
            cacheHitKnown?: (boolean|null);

            /** TurnUsage requestCount */
            requestCount?: (number|Long|null);

            /** TurnUsage firstRequestCacheHitKnown */
            firstRequestCacheHitKnown?: (boolean|null);

            /** TurnUsage firstRequestCacheHitPercent */
            firstRequestCacheHitPercent?: (number|null);

            /** TurnUsage cacheExpiry */
            cacheExpiry?: (muster.v1.ICacheExpiry|null);
        }

        /** Represents a TurnUsage. */
        class TurnUsage implements ITurnUsage {

            /**
             * Constructs a new TurnUsage.
             * @param [properties] Properties to set
             */
            constructor(properties?: muster.v1.ITurnUsage);

            /** TurnUsage model. */
            public model: string;

            /** TurnUsage inputTokens. */
            public inputTokens: (number|Long);

            /** TurnUsage outputTokens. */
            public outputTokens: (number|Long);

            /** TurnUsage cacheReadTokens. */
            public cacheReadTokens: (number|Long);

            /** TurnUsage cacheWriteTokens. */
            public cacheWriteTokens: (number|Long);

            /** TurnUsage tokensKnown. */
            public tokensKnown: boolean;

            /** TurnUsage cacheHitPercent. */
            public cacheHitPercent: number;

            /** TurnUsage costKnown. */
            public costKnown: boolean;

            /** TurnUsage costUsd. */
            public costUsd: number;

            /** TurnUsage costSource. */
            public costSource: string;

            /** TurnUsage pricingDate. */
            public pricingDate: string;

            /** TurnUsage changes. */
            public changes: muster.v1.ITurnFileChange[];

            /** TurnUsage changesIncomplete. */
            public changesIncomplete: boolean;

            /** TurnUsage cacheHitKnown. */
            public cacheHitKnown: boolean;

            /** TurnUsage requestCount. */
            public requestCount: (number|Long);

            /** TurnUsage firstRequestCacheHitKnown. */
            public firstRequestCacheHitKnown: boolean;

            /** TurnUsage firstRequestCacheHitPercent. */
            public firstRequestCacheHitPercent: number;

            /** TurnUsage cacheExpiry. */
            public cacheExpiry?: (muster.v1.ICacheExpiry|null);

            /**
             * Creates a new TurnUsage instance using the specified properties.
             * @param [properties] Properties to set
             * @returns TurnUsage instance
             */
            public static create(properties?: muster.v1.ITurnUsage): muster.v1.TurnUsage;

            /**
             * Encodes the specified TurnUsage message. Does not implicitly {@link muster.v1.TurnUsage.verify|verify} messages.
             * @param message TurnUsage message or plain object to encode
             * @param [writer] Writer to encode to
             * @returns Writer
             */
            public static encode(message: muster.v1.ITurnUsage, writer?: $protobuf.Writer): $protobuf.Writer;

            /**
             * Decodes a TurnUsage message from the specified reader or buffer.
             * @param reader Reader or buffer to decode from
             * @param [length] Message length if known beforehand
             * @returns TurnUsage
             * @throws {Error} If the payload is not a reader or valid buffer
             * @throws {$protobuf.util.ProtocolError} If required fields are missing
             */
            public static decode(reader: ($protobuf.Reader|Uint8Array), length?: number): muster.v1.TurnUsage;

            /**
             * Gets the default type url for TurnUsage
             * @param [typeUrlPrefix] your custom typeUrlPrefix(default "type.googleapis.com")
             * @returns The default type url
             */
            public static getTypeUrl(typeUrlPrefix?: string): string;
        }

        /** Properties of a CacheExpiry. */
        interface ICacheExpiry {

            /** CacheExpiry fromUnix */
            fromUnix?: (number|Long|null);

            /** CacheExpiry untilUnix */
            untilUnix?: (number|Long|null);

            /** CacheExpiry label */
            label?: (string|null);

            /** CacheExpiry detail */
            detail?: (string|null);

            /** CacheExpiry observedGapSeconds */
            observedGapSeconds?: (number|Long|null);
        }

        /** Represents a CacheExpiry. */
        class CacheExpiry implements ICacheExpiry {

            /**
             * Constructs a new CacheExpiry.
             * @param [properties] Properties to set
             */
            constructor(properties?: muster.v1.ICacheExpiry);

            /** CacheExpiry fromUnix. */
            public fromUnix: (number|Long);

            /** CacheExpiry untilUnix. */
            public untilUnix: (number|Long);

            /** CacheExpiry label. */
            public label: string;

            /** CacheExpiry detail. */
            public detail: string;

            /** CacheExpiry observedGapSeconds. */
            public observedGapSeconds: (number|Long);

            /**
             * Creates a new CacheExpiry instance using the specified properties.
             * @param [properties] Properties to set
             * @returns CacheExpiry instance
             */
            public static create(properties?: muster.v1.ICacheExpiry): muster.v1.CacheExpiry;

            /**
             * Encodes the specified CacheExpiry message. Does not implicitly {@link muster.v1.CacheExpiry.verify|verify} messages.
             * @param message CacheExpiry message or plain object to encode
             * @param [writer] Writer to encode to
             * @returns Writer
             */
            public static encode(message: muster.v1.ICacheExpiry, writer?: $protobuf.Writer): $protobuf.Writer;

            /**
             * Decodes a CacheExpiry message from the specified reader or buffer.
             * @param reader Reader or buffer to decode from
             * @param [length] Message length if known beforehand
             * @returns CacheExpiry
             * @throws {Error} If the payload is not a reader or valid buffer
             * @throws {$protobuf.util.ProtocolError} If required fields are missing
             */
            public static decode(reader: ($protobuf.Reader|Uint8Array), length?: number): muster.v1.CacheExpiry;

            /**
             * Gets the default type url for CacheExpiry
             * @param [typeUrlPrefix] your custom typeUrlPrefix(default "type.googleapis.com")
             * @returns The default type url
             */
            public static getTypeUrl(typeUrlPrefix?: string): string;
        }

        /** Properties of a TurnFileChange. */
        interface ITurnFileChange {

            /** TurnFileChange path */
            path?: (string|null);

            /** TurnFileChange previousPath */
            previousPath?: (string|null);

            /** TurnFileChange kind */
            kind?: (string|null);

            /** TurnFileChange diff */
            diff?: (string|null);

            /** TurnFileChange additions */
            additions?: (number|null);

            /** TurnFileChange deletions */
            deletions?: (number|null);

            /** TurnFileChange countsKnown */
            countsKnown?: (boolean|null);

            /** TurnFileChange truncated */
            truncated?: (boolean|null);

            /** TurnFileChange openPath */
            openPath?: (string|null);
        }

        /** Represents a TurnFileChange. */
        class TurnFileChange implements ITurnFileChange {

            /**
             * Constructs a new TurnFileChange.
             * @param [properties] Properties to set
             */
            constructor(properties?: muster.v1.ITurnFileChange);

            /** TurnFileChange path. */
            public path: string;

            /** TurnFileChange previousPath. */
            public previousPath: string;

            /** TurnFileChange kind. */
            public kind: string;

            /** TurnFileChange diff. */
            public diff: string;

            /** TurnFileChange additions. */
            public additions: number;

            /** TurnFileChange deletions. */
            public deletions: number;

            /** TurnFileChange countsKnown. */
            public countsKnown: boolean;

            /** TurnFileChange truncated. */
            public truncated: boolean;

            /** TurnFileChange openPath. */
            public openPath: string;

            /**
             * Creates a new TurnFileChange instance using the specified properties.
             * @param [properties] Properties to set
             * @returns TurnFileChange instance
             */
            public static create(properties?: muster.v1.ITurnFileChange): muster.v1.TurnFileChange;

            /**
             * Encodes the specified TurnFileChange message. Does not implicitly {@link muster.v1.TurnFileChange.verify|verify} messages.
             * @param message TurnFileChange message or plain object to encode
             * @param [writer] Writer to encode to
             * @returns Writer
             */
            public static encode(message: muster.v1.ITurnFileChange, writer?: $protobuf.Writer): $protobuf.Writer;

            /**
             * Decodes a TurnFileChange message from the specified reader or buffer.
             * @param reader Reader or buffer to decode from
             * @param [length] Message length if known beforehand
             * @returns TurnFileChange
             * @throws {Error} If the payload is not a reader or valid buffer
             * @throws {$protobuf.util.ProtocolError} If required fields are missing
             */
            public static decode(reader: ($protobuf.Reader|Uint8Array), length?: number): muster.v1.TurnFileChange;

            /**
             * Gets the default type url for TurnFileChange
             * @param [typeUrlPrefix] your custom typeUrlPrefix(default "type.googleapis.com")
             * @returns The default type url
             */
            public static getTypeUrl(typeUrlPrefix?: string): string;
        }

        /** Properties of an AgentMessagesRequest. */
        interface IAgentMessagesRequest {

            /** AgentMessagesRequest session */
            session?: (string|null);

            /** AgentMessagesRequest tail */
            tail?: (number|null);

            /** AgentMessagesRequest beforeId */
            beforeId?: (string|null);

            /** AgentMessagesRequest afterId */
            afterId?: (string|null);

            /** AgentMessagesRequest firstId */
            firstId?: (string|null);

            /** AgentMessagesRequest prefixHash */
            prefixHash?: (Uint8Array|null);

            /** AgentMessagesRequest diagnosticId */
            diagnosticId?: (string|null);

            /** AgentMessagesRequest turns */
            turns?: (number|null);

            /** AgentMessagesRequest workId */
            workId?: (string|null);

            /** AgentMessagesRequest workHash */
            workHash?: (Uint8Array|null);
        }

        /** Represents an AgentMessagesRequest. */
        class AgentMessagesRequest implements IAgentMessagesRequest {

            /**
             * Constructs a new AgentMessagesRequest.
             * @param [properties] Properties to set
             */
            constructor(properties?: muster.v1.IAgentMessagesRequest);

            /** AgentMessagesRequest session. */
            public session: string;

            /** AgentMessagesRequest tail. */
            public tail: number;

            /** AgentMessagesRequest beforeId. */
            public beforeId: string;

            /** AgentMessagesRequest afterId. */
            public afterId: string;

            /** AgentMessagesRequest firstId. */
            public firstId: string;

            /** AgentMessagesRequest prefixHash. */
            public prefixHash: Uint8Array;

            /** AgentMessagesRequest diagnosticId. */
            public diagnosticId: string;

            /** AgentMessagesRequest turns. */
            public turns: number;

            /** AgentMessagesRequest workId. */
            public workId: string;

            /** AgentMessagesRequest workHash. */
            public workHash: Uint8Array;

            /**
             * Creates a new AgentMessagesRequest instance using the specified properties.
             * @param [properties] Properties to set
             * @returns AgentMessagesRequest instance
             */
            public static create(properties?: muster.v1.IAgentMessagesRequest): muster.v1.AgentMessagesRequest;

            /**
             * Encodes the specified AgentMessagesRequest message. Does not implicitly {@link muster.v1.AgentMessagesRequest.verify|verify} messages.
             * @param message AgentMessagesRequest message or plain object to encode
             * @param [writer] Writer to encode to
             * @returns Writer
             */
            public static encode(message: muster.v1.IAgentMessagesRequest, writer?: $protobuf.Writer): $protobuf.Writer;

            /**
             * Decodes an AgentMessagesRequest message from the specified reader or buffer.
             * @param reader Reader or buffer to decode from
             * @param [length] Message length if known beforehand
             * @returns AgentMessagesRequest
             * @throws {Error} If the payload is not a reader or valid buffer
             * @throws {$protobuf.util.ProtocolError} If required fields are missing
             */
            public static decode(reader: ($protobuf.Reader|Uint8Array), length?: number): muster.v1.AgentMessagesRequest;

            /**
             * Gets the default type url for AgentMessagesRequest
             * @param [typeUrlPrefix] your custom typeUrlPrefix(default "type.googleapis.com")
             * @returns The default type url
             */
            public static getTypeUrl(typeUrlPrefix?: string): string;
        }

        /** Properties of an AgentMessagePage. */
        interface IAgentMessagePage {

            /** AgentMessagePage session */
            session?: (string|null);

            /** AgentMessagePage messages */
            messages?: (muster.v1.IAgentMessage[]|null);

            /** AgentMessagePage hasMore */
            hasMore?: (boolean|null);

            /** AgentMessagePage reset */
            reset?: (boolean|null);

            /** AgentMessagePage hasNewer */
            hasNewer?: (boolean|null);

            /** AgentMessagePage outline */
            outline?: (boolean|null);
        }

        /** Represents an AgentMessagePage. */
        class AgentMessagePage implements IAgentMessagePage {

            /**
             * Constructs a new AgentMessagePage.
             * @param [properties] Properties to set
             */
            constructor(properties?: muster.v1.IAgentMessagePage);

            /** AgentMessagePage session. */
            public session: string;

            /** AgentMessagePage messages. */
            public messages: muster.v1.IAgentMessage[];

            /** AgentMessagePage hasMore. */
            public hasMore: boolean;

            /** AgentMessagePage reset. */
            public reset: boolean;

            /** AgentMessagePage hasNewer. */
            public hasNewer: boolean;

            /** AgentMessagePage outline. */
            public outline: boolean;

            /**
             * Creates a new AgentMessagePage instance using the specified properties.
             * @param [properties] Properties to set
             * @returns AgentMessagePage instance
             */
            public static create(properties?: muster.v1.IAgentMessagePage): muster.v1.AgentMessagePage;

            /**
             * Encodes the specified AgentMessagePage message. Does not implicitly {@link muster.v1.AgentMessagePage.verify|verify} messages.
             * @param message AgentMessagePage message or plain object to encode
             * @param [writer] Writer to encode to
             * @returns Writer
             */
            public static encode(message: muster.v1.IAgentMessagePage, writer?: $protobuf.Writer): $protobuf.Writer;

            /**
             * Decodes an AgentMessagePage message from the specified reader or buffer.
             * @param reader Reader or buffer to decode from
             * @param [length] Message length if known beforehand
             * @returns AgentMessagePage
             * @throws {Error} If the payload is not a reader or valid buffer
             * @throws {$protobuf.util.ProtocolError} If required fields are missing
             */
            public static decode(reader: ($protobuf.Reader|Uint8Array), length?: number): muster.v1.AgentMessagePage;

            /**
             * Gets the default type url for AgentMessagePage
             * @param [typeUrlPrefix] your custom typeUrlPrefix(default "type.googleapis.com")
             * @returns The default type url
             */
            public static getTypeUrl(typeUrlPrefix?: string): string;
        }

        /** Properties of a PendingInteraction. */
        interface IPendingInteraction {

            /** PendingInteraction id */
            id?: (string|null);

            /** PendingInteraction session */
            session?: (string|null);

            /** PendingInteraction kind */
            kind?: (string|null);

            /** PendingInteraction prompt */
            prompt?: (string|null);

            /** PendingInteraction options */
            options?: (string[]|null);

            /** PendingInteraction questions */
            questions?: (muster.v1.IInteractionQuestion[]|null);

            /** PendingInteraction optional */
            optional?: (boolean|null);
        }

        /** Represents a PendingInteraction. */
        class PendingInteraction implements IPendingInteraction {

            /**
             * Constructs a new PendingInteraction.
             * @param [properties] Properties to set
             */
            constructor(properties?: muster.v1.IPendingInteraction);

            /** PendingInteraction id. */
            public id: string;

            /** PendingInteraction session. */
            public session: string;

            /** PendingInteraction kind. */
            public kind: string;

            /** PendingInteraction prompt. */
            public prompt: string;

            /** PendingInteraction options. */
            public options: string[];

            /** PendingInteraction questions. */
            public questions: muster.v1.IInteractionQuestion[];

            /** PendingInteraction optional. */
            public optional: boolean;

            /**
             * Creates a new PendingInteraction instance using the specified properties.
             * @param [properties] Properties to set
             * @returns PendingInteraction instance
             */
            public static create(properties?: muster.v1.IPendingInteraction): muster.v1.PendingInteraction;

            /**
             * Encodes the specified PendingInteraction message. Does not implicitly {@link muster.v1.PendingInteraction.verify|verify} messages.
             * @param message PendingInteraction message or plain object to encode
             * @param [writer] Writer to encode to
             * @returns Writer
             */
            public static encode(message: muster.v1.IPendingInteraction, writer?: $protobuf.Writer): $protobuf.Writer;

            /**
             * Decodes a PendingInteraction message from the specified reader or buffer.
             * @param reader Reader or buffer to decode from
             * @param [length] Message length if known beforehand
             * @returns PendingInteraction
             * @throws {Error} If the payload is not a reader or valid buffer
             * @throws {$protobuf.util.ProtocolError} If required fields are missing
             */
            public static decode(reader: ($protobuf.Reader|Uint8Array), length?: number): muster.v1.PendingInteraction;

            /**
             * Gets the default type url for PendingInteraction
             * @param [typeUrlPrefix] your custom typeUrlPrefix(default "type.googleapis.com")
             * @returns The default type url
             */
            public static getTypeUrl(typeUrlPrefix?: string): string;
        }

        /** Properties of an InteractionQuestion. */
        interface IInteractionQuestion {

            /** InteractionQuestion id */
            id?: (string|null);

            /** InteractionQuestion header */
            header?: (string|null);

            /** InteractionQuestion prompt */
            prompt?: (string|null);

            /** InteractionQuestion options */
            options?: (muster.v1.IQuestionOption[]|null);

            /** InteractionQuestion multiSelect */
            multiSelect?: (boolean|null);

            /** InteractionQuestion allowText */
            allowText?: (boolean|null);
        }

        /** Represents an InteractionQuestion. */
        class InteractionQuestion implements IInteractionQuestion {

            /**
             * Constructs a new InteractionQuestion.
             * @param [properties] Properties to set
             */
            constructor(properties?: muster.v1.IInteractionQuestion);

            /** InteractionQuestion id. */
            public id: string;

            /** InteractionQuestion header. */
            public header: string;

            /** InteractionQuestion prompt. */
            public prompt: string;

            /** InteractionQuestion options. */
            public options: muster.v1.IQuestionOption[];

            /** InteractionQuestion multiSelect. */
            public multiSelect: boolean;

            /** InteractionQuestion allowText. */
            public allowText: boolean;

            /**
             * Creates a new InteractionQuestion instance using the specified properties.
             * @param [properties] Properties to set
             * @returns InteractionQuestion instance
             */
            public static create(properties?: muster.v1.IInteractionQuestion): muster.v1.InteractionQuestion;

            /**
             * Encodes the specified InteractionQuestion message. Does not implicitly {@link muster.v1.InteractionQuestion.verify|verify} messages.
             * @param message InteractionQuestion message or plain object to encode
             * @param [writer] Writer to encode to
             * @returns Writer
             */
            public static encode(message: muster.v1.IInteractionQuestion, writer?: $protobuf.Writer): $protobuf.Writer;

            /**
             * Decodes an InteractionQuestion message from the specified reader or buffer.
             * @param reader Reader or buffer to decode from
             * @param [length] Message length if known beforehand
             * @returns InteractionQuestion
             * @throws {Error} If the payload is not a reader or valid buffer
             * @throws {$protobuf.util.ProtocolError} If required fields are missing
             */
            public static decode(reader: ($protobuf.Reader|Uint8Array), length?: number): muster.v1.InteractionQuestion;

            /**
             * Gets the default type url for InteractionQuestion
             * @param [typeUrlPrefix] your custom typeUrlPrefix(default "type.googleapis.com")
             * @returns The default type url
             */
            public static getTypeUrl(typeUrlPrefix?: string): string;
        }

        /** Properties of a QuestionOption. */
        interface IQuestionOption {

            /** QuestionOption id */
            id?: (string|null);

            /** QuestionOption label */
            label?: (string|null);

            /** QuestionOption description */
            description?: (string|null);
        }

        /** Represents a QuestionOption. */
        class QuestionOption implements IQuestionOption {

            /**
             * Constructs a new QuestionOption.
             * @param [properties] Properties to set
             */
            constructor(properties?: muster.v1.IQuestionOption);

            /** QuestionOption id. */
            public id: string;

            /** QuestionOption label. */
            public label: string;

            /** QuestionOption description. */
            public description: string;

            /**
             * Creates a new QuestionOption instance using the specified properties.
             * @param [properties] Properties to set
             * @returns QuestionOption instance
             */
            public static create(properties?: muster.v1.IQuestionOption): muster.v1.QuestionOption;

            /**
             * Encodes the specified QuestionOption message. Does not implicitly {@link muster.v1.QuestionOption.verify|verify} messages.
             * @param message QuestionOption message or plain object to encode
             * @param [writer] Writer to encode to
             * @returns Writer
             */
            public static encode(message: muster.v1.IQuestionOption, writer?: $protobuf.Writer): $protobuf.Writer;

            /**
             * Decodes a QuestionOption message from the specified reader or buffer.
             * @param reader Reader or buffer to decode from
             * @param [length] Message length if known beforehand
             * @returns QuestionOption
             * @throws {Error} If the payload is not a reader or valid buffer
             * @throws {$protobuf.util.ProtocolError} If required fields are missing
             */
            public static decode(reader: ($protobuf.Reader|Uint8Array), length?: number): muster.v1.QuestionOption;

            /**
             * Gets the default type url for QuestionOption
             * @param [typeUrlPrefix] your custom typeUrlPrefix(default "type.googleapis.com")
             * @returns The default type url
             */
            public static getTypeUrl(typeUrlPrefix?: string): string;
        }

        /** Properties of a QuestionAnswer. */
        interface IQuestionAnswer {

            /** QuestionAnswer questionId */
            questionId?: (string|null);

            /** QuestionAnswer optionIds */
            optionIds?: (string[]|null);

            /** QuestionAnswer text */
            text?: (string|null);
        }

        /** Represents a QuestionAnswer. */
        class QuestionAnswer implements IQuestionAnswer {

            /**
             * Constructs a new QuestionAnswer.
             * @param [properties] Properties to set
             */
            constructor(properties?: muster.v1.IQuestionAnswer);

            /** QuestionAnswer questionId. */
            public questionId: string;

            /** QuestionAnswer optionIds. */
            public optionIds: string[];

            /** QuestionAnswer text. */
            public text: string;

            /**
             * Creates a new QuestionAnswer instance using the specified properties.
             * @param [properties] Properties to set
             * @returns QuestionAnswer instance
             */
            public static create(properties?: muster.v1.IQuestionAnswer): muster.v1.QuestionAnswer;

            /**
             * Encodes the specified QuestionAnswer message. Does not implicitly {@link muster.v1.QuestionAnswer.verify|verify} messages.
             * @param message QuestionAnswer message or plain object to encode
             * @param [writer] Writer to encode to
             * @returns Writer
             */
            public static encode(message: muster.v1.IQuestionAnswer, writer?: $protobuf.Writer): $protobuf.Writer;

            /**
             * Decodes a QuestionAnswer message from the specified reader or buffer.
             * @param reader Reader or buffer to decode from
             * @param [length] Message length if known beforehand
             * @returns QuestionAnswer
             * @throws {Error} If the payload is not a reader or valid buffer
             * @throws {$protobuf.util.ProtocolError} If required fields are missing
             */
            public static decode(reader: ($protobuf.Reader|Uint8Array), length?: number): muster.v1.QuestionAnswer;

            /**
             * Gets the default type url for QuestionAnswer
             * @param [typeUrlPrefix] your custom typeUrlPrefix(default "type.googleapis.com")
             * @returns The default type url
             */
            public static getTypeUrl(typeUrlPrefix?: string): string;
        }

        /** Properties of an AgentEvent. */
        interface IAgentEvent {

            /** AgentEvent listChanged */
            listChanged?: (muster.v1.IAgentSessionPage|null);

            /** AgentEvent message */
            message?: (muster.v1.IAgentMessage|null);

            /** AgentEvent state */
            state?: (muster.v1.IAgentSession|null);

            /** AgentEvent interaction */
            interaction?: (muster.v1.IPendingInteraction|null);

            /** AgentEvent interactionResolved */
            interactionResolved?: (string|null);

            /** AgentEvent unavailable */
            unavailable?: (muster.v1.IAgentUnavailable|null);
        }

        /** Represents an AgentEvent. */
        class AgentEvent implements IAgentEvent {

            /**
             * Constructs a new AgentEvent.
             * @param [properties] Properties to set
             */
            constructor(properties?: muster.v1.IAgentEvent);

            /** AgentEvent listChanged. */
            public listChanged?: (muster.v1.IAgentSessionPage|null);

            /** AgentEvent message. */
            public message?: (muster.v1.IAgentMessage|null);

            /** AgentEvent state. */
            public state?: (muster.v1.IAgentSession|null);

            /** AgentEvent interaction. */
            public interaction?: (muster.v1.IPendingInteraction|null);

            /** AgentEvent interactionResolved. */
            public interactionResolved?: (string|null);

            /** AgentEvent unavailable. */
            public unavailable?: (muster.v1.IAgentUnavailable|null);

            /** AgentEvent ev. */
            public ev?: ("listChanged"|"message"|"state"|"interaction"|"interactionResolved"|"unavailable");

            /**
             * Creates a new AgentEvent instance using the specified properties.
             * @param [properties] Properties to set
             * @returns AgentEvent instance
             */
            public static create(properties?: muster.v1.IAgentEvent): muster.v1.AgentEvent;

            /**
             * Encodes the specified AgentEvent message. Does not implicitly {@link muster.v1.AgentEvent.verify|verify} messages.
             * @param message AgentEvent message or plain object to encode
             * @param [writer] Writer to encode to
             * @returns Writer
             */
            public static encode(message: muster.v1.IAgentEvent, writer?: $protobuf.Writer): $protobuf.Writer;

            /**
             * Decodes an AgentEvent message from the specified reader or buffer.
             * @param reader Reader or buffer to decode from
             * @param [length] Message length if known beforehand
             * @returns AgentEvent
             * @throws {Error} If the payload is not a reader or valid buffer
             * @throws {$protobuf.util.ProtocolError} If required fields are missing
             */
            public static decode(reader: ($protobuf.Reader|Uint8Array), length?: number): muster.v1.AgentEvent;

            /**
             * Gets the default type url for AgentEvent
             * @param [typeUrlPrefix] your custom typeUrlPrefix(default "type.googleapis.com")
             * @returns The default type url
             */
            public static getTypeUrl(typeUrlPrefix?: string): string;
        }

        /** Properties of an AgentUnavailable. */
        interface IAgentUnavailable {

            /** AgentUnavailable sessions */
            sessions?: (string[]|null);
        }

        /** Represents an AgentUnavailable. */
        class AgentUnavailable implements IAgentUnavailable {

            /**
             * Constructs a new AgentUnavailable.
             * @param [properties] Properties to set
             */
            constructor(properties?: muster.v1.IAgentUnavailable);

            /** AgentUnavailable sessions. */
            public sessions: string[];

            /**
             * Creates a new AgentUnavailable instance using the specified properties.
             * @param [properties] Properties to set
             * @returns AgentUnavailable instance
             */
            public static create(properties?: muster.v1.IAgentUnavailable): muster.v1.AgentUnavailable;

            /**
             * Encodes the specified AgentUnavailable message. Does not implicitly {@link muster.v1.AgentUnavailable.verify|verify} messages.
             * @param message AgentUnavailable message or plain object to encode
             * @param [writer] Writer to encode to
             * @returns Writer
             */
            public static encode(message: muster.v1.IAgentUnavailable, writer?: $protobuf.Writer): $protobuf.Writer;

            /**
             * Decodes an AgentUnavailable message from the specified reader or buffer.
             * @param reader Reader or buffer to decode from
             * @param [length] Message length if known beforehand
             * @returns AgentUnavailable
             * @throws {Error} If the payload is not a reader or valid buffer
             * @throws {$protobuf.util.ProtocolError} If required fields are missing
             */
            public static decode(reader: ($protobuf.Reader|Uint8Array), length?: number): muster.v1.AgentUnavailable;

            /**
             * Gets the default type url for AgentUnavailable
             * @param [typeUrlPrefix] your custom typeUrlPrefix(default "type.googleapis.com")
             * @returns The default type url
             */
            public static getTypeUrl(typeUrlPrefix?: string): string;
        }

        /** Properties of an AgentSendRequest. */
        interface IAgentSendRequest {

            /** AgentSendRequest opId */
            opId?: (string|null);

            /** AgentSendRequest session */
            session?: (string|null);

            /** AgentSendRequest text */
            text?: (string|null);

            /** AgentSendRequest attachments */
            attachments?: (muster.v1.IAgentAttachment[]|null);

            /** AgentSendRequest releaseUnconfirmed */
            releaseUnconfirmed?: (string|null);
        }

        /** Represents an AgentSendRequest. */
        class AgentSendRequest implements IAgentSendRequest {

            /**
             * Constructs a new AgentSendRequest.
             * @param [properties] Properties to set
             */
            constructor(properties?: muster.v1.IAgentSendRequest);

            /** AgentSendRequest opId. */
            public opId: string;

            /** AgentSendRequest session. */
            public session: string;

            /** AgentSendRequest text. */
            public text: string;

            /** AgentSendRequest attachments. */
            public attachments: muster.v1.IAgentAttachment[];

            /** AgentSendRequest releaseUnconfirmed. */
            public releaseUnconfirmed: string;

            /**
             * Creates a new AgentSendRequest instance using the specified properties.
             * @param [properties] Properties to set
             * @returns AgentSendRequest instance
             */
            public static create(properties?: muster.v1.IAgentSendRequest): muster.v1.AgentSendRequest;

            /**
             * Encodes the specified AgentSendRequest message. Does not implicitly {@link muster.v1.AgentSendRequest.verify|verify} messages.
             * @param message AgentSendRequest message or plain object to encode
             * @param [writer] Writer to encode to
             * @returns Writer
             */
            public static encode(message: muster.v1.IAgentSendRequest, writer?: $protobuf.Writer): $protobuf.Writer;

            /**
             * Decodes an AgentSendRequest message from the specified reader or buffer.
             * @param reader Reader or buffer to decode from
             * @param [length] Message length if known beforehand
             * @returns AgentSendRequest
             * @throws {Error} If the payload is not a reader or valid buffer
             * @throws {$protobuf.util.ProtocolError} If required fields are missing
             */
            public static decode(reader: ($protobuf.Reader|Uint8Array), length?: number): muster.v1.AgentSendRequest;

            /**
             * Gets the default type url for AgentSendRequest
             * @param [typeUrlPrefix] your custom typeUrlPrefix(default "type.googleapis.com")
             * @returns The default type url
             */
            public static getTypeUrl(typeUrlPrefix?: string): string;
        }

        /** Properties of an AgentAttachment. */
        interface IAgentAttachment {

            /** AgentAttachment name */
            name?: (string|null);

            /** AgentAttachment mediaType */
            mediaType?: (string|null);

            /** AgentAttachment data */
            data?: (Uint8Array|null);
        }

        /** Represents an AgentAttachment. */
        class AgentAttachment implements IAgentAttachment {

            /**
             * Constructs a new AgentAttachment.
             * @param [properties] Properties to set
             */
            constructor(properties?: muster.v1.IAgentAttachment);

            /** AgentAttachment name. */
            public name: string;

            /** AgentAttachment mediaType. */
            public mediaType: string;

            /** AgentAttachment data. */
            public data: Uint8Array;

            /**
             * Creates a new AgentAttachment instance using the specified properties.
             * @param [properties] Properties to set
             * @returns AgentAttachment instance
             */
            public static create(properties?: muster.v1.IAgentAttachment): muster.v1.AgentAttachment;

            /**
             * Encodes the specified AgentAttachment message. Does not implicitly {@link muster.v1.AgentAttachment.verify|verify} messages.
             * @param message AgentAttachment message or plain object to encode
             * @param [writer] Writer to encode to
             * @returns Writer
             */
            public static encode(message: muster.v1.IAgentAttachment, writer?: $protobuf.Writer): $protobuf.Writer;

            /**
             * Decodes an AgentAttachment message from the specified reader or buffer.
             * @param reader Reader or buffer to decode from
             * @param [length] Message length if known beforehand
             * @returns AgentAttachment
             * @throws {Error} If the payload is not a reader or valid buffer
             * @throws {$protobuf.util.ProtocolError} If required fields are missing
             */
            public static decode(reader: ($protobuf.Reader|Uint8Array), length?: number): muster.v1.AgentAttachment;

            /**
             * Gets the default type url for AgentAttachment
             * @param [typeUrlPrefix] your custom typeUrlPrefix(default "type.googleapis.com")
             * @returns The default type url
             */
            public static getTypeUrl(typeUrlPrefix?: string): string;
        }

        /** Properties of an AgentRespondRequest. */
        interface IAgentRespondRequest {

            /** AgentRespondRequest opId */
            opId?: (string|null);

            /** AgentRespondRequest interaction */
            interaction?: (string|null);

            /** AgentRespondRequest option */
            option?: (string|null);

            /** AgentRespondRequest answer */
            answer?: (string|null);

            /** AgentRespondRequest session */
            session?: (string|null);

            /** AgentRespondRequest answers */
            answers?: (muster.v1.IQuestionAnswer[]|null);
        }

        /** Represents an AgentRespondRequest. */
        class AgentRespondRequest implements IAgentRespondRequest {

            /**
             * Constructs a new AgentRespondRequest.
             * @param [properties] Properties to set
             */
            constructor(properties?: muster.v1.IAgentRespondRequest);

            /** AgentRespondRequest opId. */
            public opId: string;

            /** AgentRespondRequest interaction. */
            public interaction: string;

            /** AgentRespondRequest option. */
            public option: string;

            /** AgentRespondRequest answer. */
            public answer: string;

            /** AgentRespondRequest session. */
            public session: string;

            /** AgentRespondRequest answers. */
            public answers: muster.v1.IQuestionAnswer[];

            /**
             * Creates a new AgentRespondRequest instance using the specified properties.
             * @param [properties] Properties to set
             * @returns AgentRespondRequest instance
             */
            public static create(properties?: muster.v1.IAgentRespondRequest): muster.v1.AgentRespondRequest;

            /**
             * Encodes the specified AgentRespondRequest message. Does not implicitly {@link muster.v1.AgentRespondRequest.verify|verify} messages.
             * @param message AgentRespondRequest message or plain object to encode
             * @param [writer] Writer to encode to
             * @returns Writer
             */
            public static encode(message: muster.v1.IAgentRespondRequest, writer?: $protobuf.Writer): $protobuf.Writer;

            /**
             * Decodes an AgentRespondRequest message from the specified reader or buffer.
             * @param reader Reader or buffer to decode from
             * @param [length] Message length if known beforehand
             * @returns AgentRespondRequest
             * @throws {Error} If the payload is not a reader or valid buffer
             * @throws {$protobuf.util.ProtocolError} If required fields are missing
             */
            public static decode(reader: ($protobuf.Reader|Uint8Array), length?: number): muster.v1.AgentRespondRequest;

            /**
             * Gets the default type url for AgentRespondRequest
             * @param [typeUrlPrefix] your custom typeUrlPrefix(default "type.googleapis.com")
             * @returns The default type url
             */
            public static getTypeUrl(typeUrlPrefix?: string): string;
        }

        /** Properties of an AgentInterruptRequest. */
        interface IAgentInterruptRequest {

            /** AgentInterruptRequest opId */
            opId?: (string|null);

            /** AgentInterruptRequest session */
            session?: (string|null);
        }

        /** Represents an AgentInterruptRequest. */
        class AgentInterruptRequest implements IAgentInterruptRequest {

            /**
             * Constructs a new AgentInterruptRequest.
             * @param [properties] Properties to set
             */
            constructor(properties?: muster.v1.IAgentInterruptRequest);

            /** AgentInterruptRequest opId. */
            public opId: string;

            /** AgentInterruptRequest session. */
            public session: string;

            /**
             * Creates a new AgentInterruptRequest instance using the specified properties.
             * @param [properties] Properties to set
             * @returns AgentInterruptRequest instance
             */
            public static create(properties?: muster.v1.IAgentInterruptRequest): muster.v1.AgentInterruptRequest;

            /**
             * Encodes the specified AgentInterruptRequest message. Does not implicitly {@link muster.v1.AgentInterruptRequest.verify|verify} messages.
             * @param message AgentInterruptRequest message or plain object to encode
             * @param [writer] Writer to encode to
             * @returns Writer
             */
            public static encode(message: muster.v1.IAgentInterruptRequest, writer?: $protobuf.Writer): $protobuf.Writer;

            /**
             * Decodes an AgentInterruptRequest message from the specified reader or buffer.
             * @param reader Reader or buffer to decode from
             * @param [length] Message length if known beforehand
             * @returns AgentInterruptRequest
             * @throws {Error} If the payload is not a reader or valid buffer
             * @throws {$protobuf.util.ProtocolError} If required fields are missing
             */
            public static decode(reader: ($protobuf.Reader|Uint8Array), length?: number): muster.v1.AgentInterruptRequest;

            /**
             * Gets the default type url for AgentInterruptRequest
             * @param [typeUrlPrefix] your custom typeUrlPrefix(default "type.googleapis.com")
             * @returns The default type url
             */
            public static getTypeUrl(typeUrlPrefix?: string): string;
        }

        /** Properties of an AgentFilesRequest. */
        interface IAgentFilesRequest {

            /** AgentFilesRequest session */
            session?: (string|null);

            /** AgentFilesRequest path */
            path?: (string|null);
        }

        /** Represents an AgentFilesRequest. */
        class AgentFilesRequest implements IAgentFilesRequest {

            /**
             * Constructs a new AgentFilesRequest.
             * @param [properties] Properties to set
             */
            constructor(properties?: muster.v1.IAgentFilesRequest);

            /** AgentFilesRequest session. */
            public session: string;

            /** AgentFilesRequest path. */
            public path: string;

            /**
             * Creates a new AgentFilesRequest instance using the specified properties.
             * @param [properties] Properties to set
             * @returns AgentFilesRequest instance
             */
            public static create(properties?: muster.v1.IAgentFilesRequest): muster.v1.AgentFilesRequest;

            /**
             * Encodes the specified AgentFilesRequest message. Does not implicitly {@link muster.v1.AgentFilesRequest.verify|verify} messages.
             * @param message AgentFilesRequest message or plain object to encode
             * @param [writer] Writer to encode to
             * @returns Writer
             */
            public static encode(message: muster.v1.IAgentFilesRequest, writer?: $protobuf.Writer): $protobuf.Writer;

            /**
             * Decodes an AgentFilesRequest message from the specified reader or buffer.
             * @param reader Reader or buffer to decode from
             * @param [length] Message length if known beforehand
             * @returns AgentFilesRequest
             * @throws {Error} If the payload is not a reader or valid buffer
             * @throws {$protobuf.util.ProtocolError} If required fields are missing
             */
            public static decode(reader: ($protobuf.Reader|Uint8Array), length?: number): muster.v1.AgentFilesRequest;

            /**
             * Gets the default type url for AgentFilesRequest
             * @param [typeUrlPrefix] your custom typeUrlPrefix(default "type.googleapis.com")
             * @returns The default type url
             */
            public static getTypeUrl(typeUrlPrefix?: string): string;
        }

        /** Properties of a FileEntry. */
        interface IFileEntry {

            /** FileEntry name */
            name?: (string|null);

            /** FileEntry dir */
            dir?: (boolean|null);

            /** FileEntry size */
            size?: (number|Long|null);

            /** FileEntry modifiedUnix */
            modifiedUnix?: (number|Long|null);
        }

        /** Represents a FileEntry. */
        class FileEntry implements IFileEntry {

            /**
             * Constructs a new FileEntry.
             * @param [properties] Properties to set
             */
            constructor(properties?: muster.v1.IFileEntry);

            /** FileEntry name. */
            public name: string;

            /** FileEntry dir. */
            public dir: boolean;

            /** FileEntry size. */
            public size: (number|Long);

            /** FileEntry modifiedUnix. */
            public modifiedUnix: (number|Long);

            /**
             * Creates a new FileEntry instance using the specified properties.
             * @param [properties] Properties to set
             * @returns FileEntry instance
             */
            public static create(properties?: muster.v1.IFileEntry): muster.v1.FileEntry;

            /**
             * Encodes the specified FileEntry message. Does not implicitly {@link muster.v1.FileEntry.verify|verify} messages.
             * @param message FileEntry message or plain object to encode
             * @param [writer] Writer to encode to
             * @returns Writer
             */
            public static encode(message: muster.v1.IFileEntry, writer?: $protobuf.Writer): $protobuf.Writer;

            /**
             * Decodes a FileEntry message from the specified reader or buffer.
             * @param reader Reader or buffer to decode from
             * @param [length] Message length if known beforehand
             * @returns FileEntry
             * @throws {Error} If the payload is not a reader or valid buffer
             * @throws {$protobuf.util.ProtocolError} If required fields are missing
             */
            public static decode(reader: ($protobuf.Reader|Uint8Array), length?: number): muster.v1.FileEntry;

            /**
             * Gets the default type url for FileEntry
             * @param [typeUrlPrefix] your custom typeUrlPrefix(default "type.googleapis.com")
             * @returns The default type url
             */
            public static getTypeUrl(typeUrlPrefix?: string): string;
        }

        /** Properties of a FileList. */
        interface IFileList {

            /** FileList path */
            path?: (string|null);

            /** FileList entries */
            entries?: (muster.v1.IFileEntry[]|null);
        }

        /** Represents a FileList. */
        class FileList implements IFileList {

            /**
             * Constructs a new FileList.
             * @param [properties] Properties to set
             */
            constructor(properties?: muster.v1.IFileList);

            /** FileList path. */
            public path: string;

            /** FileList entries. */
            public entries: muster.v1.IFileEntry[];

            /**
             * Creates a new FileList instance using the specified properties.
             * @param [properties] Properties to set
             * @returns FileList instance
             */
            public static create(properties?: muster.v1.IFileList): muster.v1.FileList;

            /**
             * Encodes the specified FileList message. Does not implicitly {@link muster.v1.FileList.verify|verify} messages.
             * @param message FileList message or plain object to encode
             * @param [writer] Writer to encode to
             * @returns Writer
             */
            public static encode(message: muster.v1.IFileList, writer?: $protobuf.Writer): $protobuf.Writer;

            /**
             * Decodes a FileList message from the specified reader or buffer.
             * @param reader Reader or buffer to decode from
             * @param [length] Message length if known beforehand
             * @returns FileList
             * @throws {Error} If the payload is not a reader or valid buffer
             * @throws {$protobuf.util.ProtocolError} If required fields are missing
             */
            public static decode(reader: ($protobuf.Reader|Uint8Array), length?: number): muster.v1.FileList;

            /**
             * Gets the default type url for FileList
             * @param [typeUrlPrefix] your custom typeUrlPrefix(default "type.googleapis.com")
             * @returns The default type url
             */
            public static getTypeUrl(typeUrlPrefix?: string): string;
        }

        /** Properties of an AgentFileRequest. */
        interface IAgentFileRequest {

            /** AgentFileRequest session */
            session?: (string|null);

            /** AgentFileRequest path */
            path?: (string|null);

            /** AgentFileRequest maxBytes */
            maxBytes?: (number|Long|null);
        }

        /** Represents an AgentFileRequest. */
        class AgentFileRequest implements IAgentFileRequest {

            /**
             * Constructs a new AgentFileRequest.
             * @param [properties] Properties to set
             */
            constructor(properties?: muster.v1.IAgentFileRequest);

            /** AgentFileRequest session. */
            public session: string;

            /** AgentFileRequest path. */
            public path: string;

            /** AgentFileRequest maxBytes. */
            public maxBytes: (number|Long);

            /**
             * Creates a new AgentFileRequest instance using the specified properties.
             * @param [properties] Properties to set
             * @returns AgentFileRequest instance
             */
            public static create(properties?: muster.v1.IAgentFileRequest): muster.v1.AgentFileRequest;

            /**
             * Encodes the specified AgentFileRequest message. Does not implicitly {@link muster.v1.AgentFileRequest.verify|verify} messages.
             * @param message AgentFileRequest message or plain object to encode
             * @param [writer] Writer to encode to
             * @returns Writer
             */
            public static encode(message: muster.v1.IAgentFileRequest, writer?: $protobuf.Writer): $protobuf.Writer;

            /**
             * Decodes an AgentFileRequest message from the specified reader or buffer.
             * @param reader Reader or buffer to decode from
             * @param [length] Message length if known beforehand
             * @returns AgentFileRequest
             * @throws {Error} If the payload is not a reader or valid buffer
             * @throws {$protobuf.util.ProtocolError} If required fields are missing
             */
            public static decode(reader: ($protobuf.Reader|Uint8Array), length?: number): muster.v1.AgentFileRequest;

            /**
             * Gets the default type url for AgentFileRequest
             * @param [typeUrlPrefix] your custom typeUrlPrefix(default "type.googleapis.com")
             * @returns The default type url
             */
            public static getTypeUrl(typeUrlPrefix?: string): string;
        }

        /** Properties of a FileContent. */
        interface IFileContent {

            /** FileContent path */
            path?: (string|null);

            /** FileContent content */
            content?: (Uint8Array|null);

            /** FileContent truncated */
            truncated?: (boolean|null);
        }

        /** Represents a FileContent. */
        class FileContent implements IFileContent {

            /**
             * Constructs a new FileContent.
             * @param [properties] Properties to set
             */
            constructor(properties?: muster.v1.IFileContent);

            /** FileContent path. */
            public path: string;

            /** FileContent content. */
            public content: Uint8Array;

            /** FileContent truncated. */
            public truncated: boolean;

            /**
             * Creates a new FileContent instance using the specified properties.
             * @param [properties] Properties to set
             * @returns FileContent instance
             */
            public static create(properties?: muster.v1.IFileContent): muster.v1.FileContent;

            /**
             * Encodes the specified FileContent message. Does not implicitly {@link muster.v1.FileContent.verify|verify} messages.
             * @param message FileContent message or plain object to encode
             * @param [writer] Writer to encode to
             * @returns Writer
             */
            public static encode(message: muster.v1.IFileContent, writer?: $protobuf.Writer): $protobuf.Writer;

            /**
             * Decodes a FileContent message from the specified reader or buffer.
             * @param reader Reader or buffer to decode from
             * @param [length] Message length if known beforehand
             * @returns FileContent
             * @throws {Error} If the payload is not a reader or valid buffer
             * @throws {$protobuf.util.ProtocolError} If required fields are missing
             */
            public static decode(reader: ($protobuf.Reader|Uint8Array), length?: number): muster.v1.FileContent;

            /**
             * Gets the default type url for FileContent
             * @param [typeUrlPrefix] your custom typeUrlPrefix(default "type.googleapis.com")
             * @returns The default type url
             */
            public static getTypeUrl(typeUrlPrefix?: string): string;
        }

        /** Properties of an AgentGitRequest. */
        interface IAgentGitRequest {

            /** AgentGitRequest session */
            session?: (string|null);

            /** AgentGitRequest limit */
            limit?: (number|null);

            /** AgentGitRequest diffCommit */
            diffCommit?: (string|null);
        }

        /** Represents an AgentGitRequest. */
        class AgentGitRequest implements IAgentGitRequest {

            /**
             * Constructs a new AgentGitRequest.
             * @param [properties] Properties to set
             */
            constructor(properties?: muster.v1.IAgentGitRequest);

            /** AgentGitRequest session. */
            public session: string;

            /** AgentGitRequest limit. */
            public limit: number;

            /** AgentGitRequest diffCommit. */
            public diffCommit: string;

            /**
             * Creates a new AgentGitRequest instance using the specified properties.
             * @param [properties] Properties to set
             * @returns AgentGitRequest instance
             */
            public static create(properties?: muster.v1.IAgentGitRequest): muster.v1.AgentGitRequest;

            /**
             * Encodes the specified AgentGitRequest message. Does not implicitly {@link muster.v1.AgentGitRequest.verify|verify} messages.
             * @param message AgentGitRequest message or plain object to encode
             * @param [writer] Writer to encode to
             * @returns Writer
             */
            public static encode(message: muster.v1.IAgentGitRequest, writer?: $protobuf.Writer): $protobuf.Writer;

            /**
             * Decodes an AgentGitRequest message from the specified reader or buffer.
             * @param reader Reader or buffer to decode from
             * @param [length] Message length if known beforehand
             * @returns AgentGitRequest
             * @throws {Error} If the payload is not a reader or valid buffer
             * @throws {$protobuf.util.ProtocolError} If required fields are missing
             */
            public static decode(reader: ($protobuf.Reader|Uint8Array), length?: number): muster.v1.AgentGitRequest;

            /**
             * Gets the default type url for AgentGitRequest
             * @param [typeUrlPrefix] your custom typeUrlPrefix(default "type.googleapis.com")
             * @returns The default type url
             */
            public static getTypeUrl(typeUrlPrefix?: string): string;
        }

        /** Properties of a GitCommit. */
        interface IGitCommit {

            /** GitCommit hash */
            hash?: (string|null);

            /** GitCommit author */
            author?: (string|null);

            /** GitCommit tsUnix */
            tsUnix?: (number|Long|null);

            /** GitCommit subject */
            subject?: (string|null);
        }

        /** Represents a GitCommit. */
        class GitCommit implements IGitCommit {

            /**
             * Constructs a new GitCommit.
             * @param [properties] Properties to set
             */
            constructor(properties?: muster.v1.IGitCommit);

            /** GitCommit hash. */
            public hash: string;

            /** GitCommit author. */
            public author: string;

            /** GitCommit tsUnix. */
            public tsUnix: (number|Long);

            /** GitCommit subject. */
            public subject: string;

            /**
             * Creates a new GitCommit instance using the specified properties.
             * @param [properties] Properties to set
             * @returns GitCommit instance
             */
            public static create(properties?: muster.v1.IGitCommit): muster.v1.GitCommit;

            /**
             * Encodes the specified GitCommit message. Does not implicitly {@link muster.v1.GitCommit.verify|verify} messages.
             * @param message GitCommit message or plain object to encode
             * @param [writer] Writer to encode to
             * @returns Writer
             */
            public static encode(message: muster.v1.IGitCommit, writer?: $protobuf.Writer): $protobuf.Writer;

            /**
             * Decodes a GitCommit message from the specified reader or buffer.
             * @param reader Reader or buffer to decode from
             * @param [length] Message length if known beforehand
             * @returns GitCommit
             * @throws {Error} If the payload is not a reader or valid buffer
             * @throws {$protobuf.util.ProtocolError} If required fields are missing
             */
            public static decode(reader: ($protobuf.Reader|Uint8Array), length?: number): muster.v1.GitCommit;

            /**
             * Gets the default type url for GitCommit
             * @param [typeUrlPrefix] your custom typeUrlPrefix(default "type.googleapis.com")
             * @returns The default type url
             */
            public static getTypeUrl(typeUrlPrefix?: string): string;
        }

        /** Properties of a GitLog. */
        interface IGitLog {

            /** GitLog commits */
            commits?: (muster.v1.IGitCommit[]|null);

            /** GitLog diff */
            diff?: (string|null);
        }

        /** Represents a GitLog. */
        class GitLog implements IGitLog {

            /**
             * Constructs a new GitLog.
             * @param [properties] Properties to set
             */
            constructor(properties?: muster.v1.IGitLog);

            /** GitLog commits. */
            public commits: muster.v1.IGitCommit[];

            /** GitLog diff. */
            public diff: string;

            /**
             * Creates a new GitLog instance using the specified properties.
             * @param [properties] Properties to set
             * @returns GitLog instance
             */
            public static create(properties?: muster.v1.IGitLog): muster.v1.GitLog;

            /**
             * Encodes the specified GitLog message. Does not implicitly {@link muster.v1.GitLog.verify|verify} messages.
             * @param message GitLog message or plain object to encode
             * @param [writer] Writer to encode to
             * @returns Writer
             */
            public static encode(message: muster.v1.IGitLog, writer?: $protobuf.Writer): $protobuf.Writer;

            /**
             * Decodes a GitLog message from the specified reader or buffer.
             * @param reader Reader or buffer to decode from
             * @param [length] Message length if known beforehand
             * @returns GitLog
             * @throws {Error} If the payload is not a reader or valid buffer
             * @throws {$protobuf.util.ProtocolError} If required fields are missing
             */
            public static decode(reader: ($protobuf.Reader|Uint8Array), length?: number): muster.v1.GitLog;

            /**
             * Gets the default type url for GitLog
             * @param [typeUrlPrefix] your custom typeUrlPrefix(default "type.googleapis.com")
             * @returns The default type url
             */
            public static getTypeUrl(typeUrlPrefix?: string): string;
        }

        /** Properties of an AgentChatsRequest. */
        interface IAgentChatsRequest {

            /** AgentChatsRequest provider */
            provider?: (string|null);

            /** AgentChatsRequest fullHistory */
            fullHistory?: (boolean|null);

            /** AgentChatsRequest opId */
            opId?: (string|null);
        }

        /** Represents an AgentChatsRequest. */
        class AgentChatsRequest implements IAgentChatsRequest {

            /**
             * Constructs a new AgentChatsRequest.
             * @param [properties] Properties to set
             */
            constructor(properties?: muster.v1.IAgentChatsRequest);

            /** AgentChatsRequest provider. */
            public provider: string;

            /** AgentChatsRequest fullHistory. */
            public fullHistory: boolean;

            /** AgentChatsRequest opId. */
            public opId: string;

            /**
             * Creates a new AgentChatsRequest instance using the specified properties.
             * @param [properties] Properties to set
             * @returns AgentChatsRequest instance
             */
            public static create(properties?: muster.v1.IAgentChatsRequest): muster.v1.AgentChatsRequest;

            /**
             * Encodes the specified AgentChatsRequest message. Does not implicitly {@link muster.v1.AgentChatsRequest.verify|verify} messages.
             * @param message AgentChatsRequest message or plain object to encode
             * @param [writer] Writer to encode to
             * @returns Writer
             */
            public static encode(message: muster.v1.IAgentChatsRequest, writer?: $protobuf.Writer): $protobuf.Writer;

            /**
             * Decodes an AgentChatsRequest message from the specified reader or buffer.
             * @param reader Reader or buffer to decode from
             * @param [length] Message length if known beforehand
             * @returns AgentChatsRequest
             * @throws {Error} If the payload is not a reader or valid buffer
             * @throws {$protobuf.util.ProtocolError} If required fields are missing
             */
            public static decode(reader: ($protobuf.Reader|Uint8Array), length?: number): muster.v1.AgentChatsRequest;

            /**
             * Gets the default type url for AgentChatsRequest
             * @param [typeUrlPrefix] your custom typeUrlPrefix(default "type.googleapis.com")
             * @returns The default type url
             */
            public static getTypeUrl(typeUrlPrefix?: string): string;
        }

        /** Properties of an AgentChatCatalog. */
        interface IAgentChatCatalog {

            /** AgentChatCatalog provider */
            provider?: (string|null);

            /** AgentChatCatalog appRunning */
            appRunning?: (boolean|null);

            /** AgentChatCatalog chatMode */
            chatMode?: (boolean|null);

            /** AgentChatCatalog chats */
            chats?: (muster.v1.IAgentChat[]|null);

            /** AgentChatCatalog current */
            current?: (string|null);

            /** AgentChatCatalog newSession */
            newSession?: (string|null);

            /** AgentChatCatalog busy */
            busy?: (string|null);

            /** AgentChatCatalog historyComplete */
            historyComplete?: (boolean|null);

            /** AgentChatCatalog historyWarning */
            historyWarning?: (string|null);

            /** AgentChatCatalog agentWorking */
            agentWorking?: (boolean|null);
        }

        /** Represents an AgentChatCatalog. */
        class AgentChatCatalog implements IAgentChatCatalog {

            /**
             * Constructs a new AgentChatCatalog.
             * @param [properties] Properties to set
             */
            constructor(properties?: muster.v1.IAgentChatCatalog);

            /** AgentChatCatalog provider. */
            public provider: string;

            /** AgentChatCatalog appRunning. */
            public appRunning: boolean;

            /** AgentChatCatalog chatMode. */
            public chatMode: boolean;

            /** AgentChatCatalog chats. */
            public chats: muster.v1.IAgentChat[];

            /** AgentChatCatalog current. */
            public current: string;

            /** AgentChatCatalog newSession. */
            public newSession: string;

            /** AgentChatCatalog busy. */
            public busy: string;

            /** AgentChatCatalog historyComplete. */
            public historyComplete: boolean;

            /** AgentChatCatalog historyWarning. */
            public historyWarning: string;

            /** AgentChatCatalog agentWorking. */
            public agentWorking: boolean;

            /**
             * Creates a new AgentChatCatalog instance using the specified properties.
             * @param [properties] Properties to set
             * @returns AgentChatCatalog instance
             */
            public static create(properties?: muster.v1.IAgentChatCatalog): muster.v1.AgentChatCatalog;

            /**
             * Encodes the specified AgentChatCatalog message. Does not implicitly {@link muster.v1.AgentChatCatalog.verify|verify} messages.
             * @param message AgentChatCatalog message or plain object to encode
             * @param [writer] Writer to encode to
             * @returns Writer
             */
            public static encode(message: muster.v1.IAgentChatCatalog, writer?: $protobuf.Writer): $protobuf.Writer;

            /**
             * Decodes an AgentChatCatalog message from the specified reader or buffer.
             * @param reader Reader or buffer to decode from
             * @param [length] Message length if known beforehand
             * @returns AgentChatCatalog
             * @throws {Error} If the payload is not a reader or valid buffer
             * @throws {$protobuf.util.ProtocolError} If required fields are missing
             */
            public static decode(reader: ($protobuf.Reader|Uint8Array), length?: number): muster.v1.AgentChatCatalog;

            /**
             * Gets the default type url for AgentChatCatalog
             * @param [typeUrlPrefix] your custom typeUrlPrefix(default "type.googleapis.com")
             * @returns The default type url
             */
            public static getTypeUrl(typeUrlPrefix?: string): string;
        }

        /** Properties of an AgentChat. */
        interface IAgentChat {

            /** AgentChat id */
            id?: (string|null);

            /** AgentChat title */
            title?: (string|null);

            /** AgentChat current */
            current?: (boolean|null);
        }

        /** Represents an AgentChat. */
        class AgentChat implements IAgentChat {

            /**
             * Constructs a new AgentChat.
             * @param [properties] Properties to set
             */
            constructor(properties?: muster.v1.IAgentChat);

            /** AgentChat id. */
            public id: string;

            /** AgentChat title. */
            public title: string;

            /** AgentChat current. */
            public current: boolean;

            /**
             * Creates a new AgentChat instance using the specified properties.
             * @param [properties] Properties to set
             * @returns AgentChat instance
             */
            public static create(properties?: muster.v1.IAgentChat): muster.v1.AgentChat;

            /**
             * Encodes the specified AgentChat message. Does not implicitly {@link muster.v1.AgentChat.verify|verify} messages.
             * @param message AgentChat message or plain object to encode
             * @param [writer] Writer to encode to
             * @returns Writer
             */
            public static encode(message: muster.v1.IAgentChat, writer?: $protobuf.Writer): $protobuf.Writer;

            /**
             * Decodes an AgentChat message from the specified reader or buffer.
             * @param reader Reader or buffer to decode from
             * @param [length] Message length if known beforehand
             * @returns AgentChat
             * @throws {Error} If the payload is not a reader or valid buffer
             * @throws {$protobuf.util.ProtocolError} If required fields are missing
             */
            public static decode(reader: ($protobuf.Reader|Uint8Array), length?: number): muster.v1.AgentChat;

            /**
             * Gets the default type url for AgentChat
             * @param [typeUrlPrefix] your custom typeUrlPrefix(default "type.googleapis.com")
             * @returns The default type url
             */
            public static getTypeUrl(typeUrlPrefix?: string): string;
        }

        /** Properties of an AgentChatOpenRequest. */
        interface IAgentChatOpenRequest {

            /** AgentChatOpenRequest provider */
            provider?: (string|null);

            /** AgentChatOpenRequest chat */
            chat?: (string|null);

            /** AgentChatOpenRequest opId */
            opId?: (string|null);
        }

        /** Represents an AgentChatOpenRequest. */
        class AgentChatOpenRequest implements IAgentChatOpenRequest {

            /**
             * Constructs a new AgentChatOpenRequest.
             * @param [properties] Properties to set
             */
            constructor(properties?: muster.v1.IAgentChatOpenRequest);

            /** AgentChatOpenRequest provider. */
            public provider: string;

            /** AgentChatOpenRequest chat. */
            public chat: string;

            /** AgentChatOpenRequest opId. */
            public opId: string;

            /**
             * Creates a new AgentChatOpenRequest instance using the specified properties.
             * @param [properties] Properties to set
             * @returns AgentChatOpenRequest instance
             */
            public static create(properties?: muster.v1.IAgentChatOpenRequest): muster.v1.AgentChatOpenRequest;

            /**
             * Encodes the specified AgentChatOpenRequest message. Does not implicitly {@link muster.v1.AgentChatOpenRequest.verify|verify} messages.
             * @param message AgentChatOpenRequest message or plain object to encode
             * @param [writer] Writer to encode to
             * @returns Writer
             */
            public static encode(message: muster.v1.IAgentChatOpenRequest, writer?: $protobuf.Writer): $protobuf.Writer;

            /**
             * Decodes an AgentChatOpenRequest message from the specified reader or buffer.
             * @param reader Reader or buffer to decode from
             * @param [length] Message length if known beforehand
             * @returns AgentChatOpenRequest
             * @throws {Error} If the payload is not a reader or valid buffer
             * @throws {$protobuf.util.ProtocolError} If required fields are missing
             */
            public static decode(reader: ($protobuf.Reader|Uint8Array), length?: number): muster.v1.AgentChatOpenRequest;

            /**
             * Gets the default type url for AgentChatOpenRequest
             * @param [typeUrlPrefix] your custom typeUrlPrefix(default "type.googleapis.com")
             * @returns The default type url
             */
            public static getTypeUrl(typeUrlPrefix?: string): string;
        }

        /** Properties of an AgentChatOption. */
        interface IAgentChatOption {

            /** AgentChatOption name */
            name?: (string|null);

            /** AgentChatOption detail */
            detail?: (string|null);

            /** AgentChatOption selected */
            selected?: (boolean|null);
        }

        /** Represents an AgentChatOption. */
        class AgentChatOption implements IAgentChatOption {

            /**
             * Constructs a new AgentChatOption.
             * @param [properties] Properties to set
             */
            constructor(properties?: muster.v1.IAgentChatOption);

            /** AgentChatOption name. */
            public name: string;

            /** AgentChatOption detail. */
            public detail: string;

            /** AgentChatOption selected. */
            public selected: boolean;

            /**
             * Creates a new AgentChatOption instance using the specified properties.
             * @param [properties] Properties to set
             * @returns AgentChatOption instance
             */
            public static create(properties?: muster.v1.IAgentChatOption): muster.v1.AgentChatOption;

            /**
             * Encodes the specified AgentChatOption message. Does not implicitly {@link muster.v1.AgentChatOption.verify|verify} messages.
             * @param message AgentChatOption message or plain object to encode
             * @param [writer] Writer to encode to
             * @returns Writer
             */
            public static encode(message: muster.v1.IAgentChatOption, writer?: $protobuf.Writer): $protobuf.Writer;

            /**
             * Decodes an AgentChatOption message from the specified reader or buffer.
             * @param reader Reader or buffer to decode from
             * @param [length] Message length if known beforehand
             * @returns AgentChatOption
             * @throws {Error} If the payload is not a reader or valid buffer
             * @throws {$protobuf.util.ProtocolError} If required fields are missing
             */
            public static decode(reader: ($protobuf.Reader|Uint8Array), length?: number): muster.v1.AgentChatOption;

            /**
             * Gets the default type url for AgentChatOption
             * @param [typeUrlPrefix] your custom typeUrlPrefix(default "type.googleapis.com")
             * @returns The default type url
             */
            public static getTypeUrl(typeUrlPrefix?: string): string;
        }

        /** Properties of an AgentChatOptions. */
        interface IAgentChatOptions {

            /** AgentChatOptions session */
            session?: (string|null);

            /** AgentChatOptions models */
            models?: (muster.v1.IAgentChatOption[]|null);

            /** AgentChatOptions efforts */
            efforts?: (muster.v1.IAgentChatOption[]|null);

            /** AgentChatOptions effort */
            effort?: (string|null);

            /** AgentChatOptions note */
            note?: (string|null);

            /** AgentChatOptions modelFixed */
            modelFixed?: (boolean|null);
        }

        /** Represents an AgentChatOptions. */
        class AgentChatOptions implements IAgentChatOptions {

            /**
             * Constructs a new AgentChatOptions.
             * @param [properties] Properties to set
             */
            constructor(properties?: muster.v1.IAgentChatOptions);

            /** AgentChatOptions session. */
            public session: string;

            /** AgentChatOptions models. */
            public models: muster.v1.IAgentChatOption[];

            /** AgentChatOptions efforts. */
            public efforts: muster.v1.IAgentChatOption[];

            /** AgentChatOptions effort. */
            public effort: string;

            /** AgentChatOptions note. */
            public note: string;

            /** AgentChatOptions modelFixed. */
            public modelFixed: boolean;

            /**
             * Creates a new AgentChatOptions instance using the specified properties.
             * @param [properties] Properties to set
             * @returns AgentChatOptions instance
             */
            public static create(properties?: muster.v1.IAgentChatOptions): muster.v1.AgentChatOptions;

            /**
             * Encodes the specified AgentChatOptions message. Does not implicitly {@link muster.v1.AgentChatOptions.verify|verify} messages.
             * @param message AgentChatOptions message or plain object to encode
             * @param [writer] Writer to encode to
             * @returns Writer
             */
            public static encode(message: muster.v1.IAgentChatOptions, writer?: $protobuf.Writer): $protobuf.Writer;

            /**
             * Decodes an AgentChatOptions message from the specified reader or buffer.
             * @param reader Reader or buffer to decode from
             * @param [length] Message length if known beforehand
             * @returns AgentChatOptions
             * @throws {Error} If the payload is not a reader or valid buffer
             * @throws {$protobuf.util.ProtocolError} If required fields are missing
             */
            public static decode(reader: ($protobuf.Reader|Uint8Array), length?: number): muster.v1.AgentChatOptions;

            /**
             * Gets the default type url for AgentChatOptions
             * @param [typeUrlPrefix] your custom typeUrlPrefix(default "type.googleapis.com")
             * @returns The default type url
             */
            public static getTypeUrl(typeUrlPrefix?: string): string;
        }

        /** Properties of an AgentChatOptionsRequest. */
        interface IAgentChatOptionsRequest {

            /** AgentChatOptionsRequest session */
            session?: (string|null);

            /** AgentChatOptionsRequest opId */
            opId?: (string|null);
        }

        /** Represents an AgentChatOptionsRequest. */
        class AgentChatOptionsRequest implements IAgentChatOptionsRequest {

            /**
             * Constructs a new AgentChatOptionsRequest.
             * @param [properties] Properties to set
             */
            constructor(properties?: muster.v1.IAgentChatOptionsRequest);

            /** AgentChatOptionsRequest session. */
            public session: string;

            /** AgentChatOptionsRequest opId. */
            public opId: string;

            /**
             * Creates a new AgentChatOptionsRequest instance using the specified properties.
             * @param [properties] Properties to set
             * @returns AgentChatOptionsRequest instance
             */
            public static create(properties?: muster.v1.IAgentChatOptionsRequest): muster.v1.AgentChatOptionsRequest;

            /**
             * Encodes the specified AgentChatOptionsRequest message. Does not implicitly {@link muster.v1.AgentChatOptionsRequest.verify|verify} messages.
             * @param message AgentChatOptionsRequest message or plain object to encode
             * @param [writer] Writer to encode to
             * @returns Writer
             */
            public static encode(message: muster.v1.IAgentChatOptionsRequest, writer?: $protobuf.Writer): $protobuf.Writer;

            /**
             * Decodes an AgentChatOptionsRequest message from the specified reader or buffer.
             * @param reader Reader or buffer to decode from
             * @param [length] Message length if known beforehand
             * @returns AgentChatOptionsRequest
             * @throws {Error} If the payload is not a reader or valid buffer
             * @throws {$protobuf.util.ProtocolError} If required fields are missing
             */
            public static decode(reader: ($protobuf.Reader|Uint8Array), length?: number): muster.v1.AgentChatOptionsRequest;

            /**
             * Gets the default type url for AgentChatOptionsRequest
             * @param [typeUrlPrefix] your custom typeUrlPrefix(default "type.googleapis.com")
             * @returns The default type url
             */
            public static getTypeUrl(typeUrlPrefix?: string): string;
        }

        /** Properties of an AgentChatSetOptionsRequest. */
        interface IAgentChatSetOptionsRequest {

            /** AgentChatSetOptionsRequest session */
            session?: (string|null);

            /** AgentChatSetOptionsRequest model */
            model?: (string|null);

            /** AgentChatSetOptionsRequest effort */
            effort?: (string|null);

            /** AgentChatSetOptionsRequest opId */
            opId?: (string|null);
        }

        /** Represents an AgentChatSetOptionsRequest. */
        class AgentChatSetOptionsRequest implements IAgentChatSetOptionsRequest {

            /**
             * Constructs a new AgentChatSetOptionsRequest.
             * @param [properties] Properties to set
             */
            constructor(properties?: muster.v1.IAgentChatSetOptionsRequest);

            /** AgentChatSetOptionsRequest session. */
            public session: string;

            /** AgentChatSetOptionsRequest model. */
            public model: string;

            /** AgentChatSetOptionsRequest effort. */
            public effort: string;

            /** AgentChatSetOptionsRequest opId. */
            public opId: string;

            /**
             * Creates a new AgentChatSetOptionsRequest instance using the specified properties.
             * @param [properties] Properties to set
             * @returns AgentChatSetOptionsRequest instance
             */
            public static create(properties?: muster.v1.IAgentChatSetOptionsRequest): muster.v1.AgentChatSetOptionsRequest;

            /**
             * Encodes the specified AgentChatSetOptionsRequest message. Does not implicitly {@link muster.v1.AgentChatSetOptionsRequest.verify|verify} messages.
             * @param message AgentChatSetOptionsRequest message or plain object to encode
             * @param [writer] Writer to encode to
             * @returns Writer
             */
            public static encode(message: muster.v1.IAgentChatSetOptionsRequest, writer?: $protobuf.Writer): $protobuf.Writer;

            /**
             * Decodes an AgentChatSetOptionsRequest message from the specified reader or buffer.
             * @param reader Reader or buffer to decode from
             * @param [length] Message length if known beforehand
             * @returns AgentChatSetOptionsRequest
             * @throws {Error} If the payload is not a reader or valid buffer
             * @throws {$protobuf.util.ProtocolError} If required fields are missing
             */
            public static decode(reader: ($protobuf.Reader|Uint8Array), length?: number): muster.v1.AgentChatSetOptionsRequest;

            /**
             * Gets the default type url for AgentChatSetOptionsRequest
             * @param [typeUrlPrefix] your custom typeUrlPrefix(default "type.googleapis.com")
             * @returns The default type url
             */
            public static getTypeUrl(typeUrlPrefix?: string): string;
        }

        /** Properties of a BrowserCallRequest. */
        interface IBrowserCallRequest {

            /** BrowserCallRequest opId */
            opId?: (string|null);

            /** BrowserCallRequest json */
            json?: (string|null);
        }

        /** Represents a BrowserCallRequest. */
        class BrowserCallRequest implements IBrowserCallRequest {

            /**
             * Constructs a new BrowserCallRequest.
             * @param [properties] Properties to set
             */
            constructor(properties?: muster.v1.IBrowserCallRequest);

            /** BrowserCallRequest opId. */
            public opId: string;

            /** BrowserCallRequest json. */
            public json: string;

            /**
             * Creates a new BrowserCallRequest instance using the specified properties.
             * @param [properties] Properties to set
             * @returns BrowserCallRequest instance
             */
            public static create(properties?: muster.v1.IBrowserCallRequest): muster.v1.BrowserCallRequest;

            /**
             * Encodes the specified BrowserCallRequest message. Does not implicitly {@link muster.v1.BrowserCallRequest.verify|verify} messages.
             * @param message BrowserCallRequest message or plain object to encode
             * @param [writer] Writer to encode to
             * @returns Writer
             */
            public static encode(message: muster.v1.IBrowserCallRequest, writer?: $protobuf.Writer): $protobuf.Writer;

            /**
             * Decodes a BrowserCallRequest message from the specified reader or buffer.
             * @param reader Reader or buffer to decode from
             * @param [length] Message length if known beforehand
             * @returns BrowserCallRequest
             * @throws {Error} If the payload is not a reader or valid buffer
             * @throws {$protobuf.util.ProtocolError} If required fields are missing
             */
            public static decode(reader: ($protobuf.Reader|Uint8Array), length?: number): muster.v1.BrowserCallRequest;

            /**
             * Gets the default type url for BrowserCallRequest
             * @param [typeUrlPrefix] your custom typeUrlPrefix(default "type.googleapis.com")
             * @returns The default type url
             */
            public static getTypeUrl(typeUrlPrefix?: string): string;
        }

        /** Properties of a BrowserSetupRequest. */
        interface IBrowserSetupRequest {

            /** BrowserSetupRequest install */
            install?: (boolean|null);
        }

        /** Represents a BrowserSetupRequest. */
        class BrowserSetupRequest implements IBrowserSetupRequest {

            /**
             * Constructs a new BrowserSetupRequest.
             * @param [properties] Properties to set
             */
            constructor(properties?: muster.v1.IBrowserSetupRequest);

            /** BrowserSetupRequest install. */
            public install: boolean;

            /**
             * Creates a new BrowserSetupRequest instance using the specified properties.
             * @param [properties] Properties to set
             * @returns BrowserSetupRequest instance
             */
            public static create(properties?: muster.v1.IBrowserSetupRequest): muster.v1.BrowserSetupRequest;

            /**
             * Encodes the specified BrowserSetupRequest message. Does not implicitly {@link muster.v1.BrowserSetupRequest.verify|verify} messages.
             * @param message BrowserSetupRequest message or plain object to encode
             * @param [writer] Writer to encode to
             * @returns Writer
             */
            public static encode(message: muster.v1.IBrowserSetupRequest, writer?: $protobuf.Writer): $protobuf.Writer;

            /**
             * Decodes a BrowserSetupRequest message from the specified reader or buffer.
             * @param reader Reader or buffer to decode from
             * @param [length] Message length if known beforehand
             * @returns BrowserSetupRequest
             * @throws {Error} If the payload is not a reader or valid buffer
             * @throws {$protobuf.util.ProtocolError} If required fields are missing
             */
            public static decode(reader: ($protobuf.Reader|Uint8Array), length?: number): muster.v1.BrowserSetupRequest;

            /**
             * Gets the default type url for BrowserSetupRequest
             * @param [typeUrlPrefix] your custom typeUrlPrefix(default "type.googleapis.com")
             * @returns The default type url
             */
            public static getTypeUrl(typeUrlPrefix?: string): string;
        }

        /** Properties of a BrowserStatus. */
        interface IBrowserStatus {

            /** BrowserStatus installed */
            installed?: (boolean|null);

            /** BrowserStatus connected */
            connected?: (boolean|null);

            /** BrowserStatus extensionPath */
            extensionPath?: (string|null);

            /** BrowserStatus message */
            message?: (string|null);
        }

        /** Represents a BrowserStatus. */
        class BrowserStatus implements IBrowserStatus {

            /**
             * Constructs a new BrowserStatus.
             * @param [properties] Properties to set
             */
            constructor(properties?: muster.v1.IBrowserStatus);

            /** BrowserStatus installed. */
            public installed: boolean;

            /** BrowserStatus connected. */
            public connected: boolean;

            /** BrowserStatus extensionPath. */
            public extensionPath: string;

            /** BrowserStatus message. */
            public message: string;

            /**
             * Creates a new BrowserStatus instance using the specified properties.
             * @param [properties] Properties to set
             * @returns BrowserStatus instance
             */
            public static create(properties?: muster.v1.IBrowserStatus): muster.v1.BrowserStatus;

            /**
             * Encodes the specified BrowserStatus message. Does not implicitly {@link muster.v1.BrowserStatus.verify|verify} messages.
             * @param message BrowserStatus message or plain object to encode
             * @param [writer] Writer to encode to
             * @returns Writer
             */
            public static encode(message: muster.v1.IBrowserStatus, writer?: $protobuf.Writer): $protobuf.Writer;

            /**
             * Decodes a BrowserStatus message from the specified reader or buffer.
             * @param reader Reader or buffer to decode from
             * @param [length] Message length if known beforehand
             * @returns BrowserStatus
             * @throws {Error} If the payload is not a reader or valid buffer
             * @throws {$protobuf.util.ProtocolError} If required fields are missing
             */
            public static decode(reader: ($protobuf.Reader|Uint8Array), length?: number): muster.v1.BrowserStatus;

            /**
             * Gets the default type url for BrowserStatus
             * @param [typeUrlPrefix] your custom typeUrlPrefix(default "type.googleapis.com")
             * @returns The default type url
             */
            public static getTypeUrl(typeUrlPrefix?: string): string;
        }

        /** Properties of an AgentTerminalRequest. */
        interface IAgentTerminalRequest {

            /** AgentTerminalRequest session */
            session?: (string|null);

            /** AgentTerminalRequest opId */
            opId?: (string|null);

            /** AgentTerminalRequest action */
            action?: (muster.v1.AgentTerminalRequest.Action|null);
        }

        /** Represents an AgentTerminalRequest. */
        class AgentTerminalRequest implements IAgentTerminalRequest {

            /**
             * Constructs a new AgentTerminalRequest.
             * @param [properties] Properties to set
             */
            constructor(properties?: muster.v1.IAgentTerminalRequest);

            /** AgentTerminalRequest session. */
            public session: string;

            /** AgentTerminalRequest opId. */
            public opId: string;

            /** AgentTerminalRequest action. */
            public action: muster.v1.AgentTerminalRequest.Action;

            /**
             * Creates a new AgentTerminalRequest instance using the specified properties.
             * @param [properties] Properties to set
             * @returns AgentTerminalRequest instance
             */
            public static create(properties?: muster.v1.IAgentTerminalRequest): muster.v1.AgentTerminalRequest;

            /**
             * Encodes the specified AgentTerminalRequest message. Does not implicitly {@link muster.v1.AgentTerminalRequest.verify|verify} messages.
             * @param message AgentTerminalRequest message or plain object to encode
             * @param [writer] Writer to encode to
             * @returns Writer
             */
            public static encode(message: muster.v1.IAgentTerminalRequest, writer?: $protobuf.Writer): $protobuf.Writer;

            /**
             * Decodes an AgentTerminalRequest message from the specified reader or buffer.
             * @param reader Reader or buffer to decode from
             * @param [length] Message length if known beforehand
             * @returns AgentTerminalRequest
             * @throws {Error} If the payload is not a reader or valid buffer
             * @throws {$protobuf.util.ProtocolError} If required fields are missing
             */
            public static decode(reader: ($protobuf.Reader|Uint8Array), length?: number): muster.v1.AgentTerminalRequest;

            /**
             * Gets the default type url for AgentTerminalRequest
             * @param [typeUrlPrefix] your custom typeUrlPrefix(default "type.googleapis.com")
             * @returns The default type url
             */
            public static getTypeUrl(typeUrlPrefix?: string): string;
        }

        namespace AgentTerminalRequest {

            /** Action enum. */
            enum Action {
                START = 0,
                END = 1,
                RESTART = 2
            }
        }

        /** Properties of a TerminalRunRequest. */
        interface ITerminalRunRequest {

            /** TerminalRunRequest session */
            session?: (string|null);

            /** TerminalRunRequest opId */
            opId?: (string|null);

            /** TerminalRunRequest code */
            code?: (string|null);

            /** TerminalRunRequest language */
            language?: (string|null);

            /** TerminalRunRequest sourceMessage */
            sourceMessage?: (string|null);

            /** TerminalRunRequest cwd */
            cwd?: (string|null);

            /** TerminalRunRequest autoReturn */
            autoReturn?: (boolean|null);
        }

        /** Represents a TerminalRunRequest. */
        class TerminalRunRequest implements ITerminalRunRequest {

            /**
             * Constructs a new TerminalRunRequest.
             * @param [properties] Properties to set
             */
            constructor(properties?: muster.v1.ITerminalRunRequest);

            /** TerminalRunRequest session. */
            public session: string;

            /** TerminalRunRequest opId. */
            public opId: string;

            /** TerminalRunRequest code. */
            public code: string;

            /** TerminalRunRequest language. */
            public language: string;

            /** TerminalRunRequest sourceMessage. */
            public sourceMessage: string;

            /** TerminalRunRequest cwd. */
            public cwd: string;

            /** TerminalRunRequest autoReturn. */
            public autoReturn: boolean;

            /**
             * Creates a new TerminalRunRequest instance using the specified properties.
             * @param [properties] Properties to set
             * @returns TerminalRunRequest instance
             */
            public static create(properties?: muster.v1.ITerminalRunRequest): muster.v1.TerminalRunRequest;

            /**
             * Encodes the specified TerminalRunRequest message. Does not implicitly {@link muster.v1.TerminalRunRequest.verify|verify} messages.
             * @param message TerminalRunRequest message or plain object to encode
             * @param [writer] Writer to encode to
             * @returns Writer
             */
            public static encode(message: muster.v1.ITerminalRunRequest, writer?: $protobuf.Writer): $protobuf.Writer;

            /**
             * Decodes a TerminalRunRequest message from the specified reader or buffer.
             * @param reader Reader or buffer to decode from
             * @param [length] Message length if known beforehand
             * @returns TerminalRunRequest
             * @throws {Error} If the payload is not a reader or valid buffer
             * @throws {$protobuf.util.ProtocolError} If required fields are missing
             */
            public static decode(reader: ($protobuf.Reader|Uint8Array), length?: number): muster.v1.TerminalRunRequest;

            /**
             * Gets the default type url for TerminalRunRequest
             * @param [typeUrlPrefix] your custom typeUrlPrefix(default "type.googleapis.com")
             * @returns The default type url
             */
            public static getTypeUrl(typeUrlPrefix?: string): string;
        }

        /** Properties of a TerminalRunsRequest. */
        interface ITerminalRunsRequest {

            /** TerminalRunsRequest session */
            session?: (string|null);
        }

        /** Represents a TerminalRunsRequest. */
        class TerminalRunsRequest implements ITerminalRunsRequest {

            /**
             * Constructs a new TerminalRunsRequest.
             * @param [properties] Properties to set
             */
            constructor(properties?: muster.v1.ITerminalRunsRequest);

            /** TerminalRunsRequest session. */
            public session: string;

            /**
             * Creates a new TerminalRunsRequest instance using the specified properties.
             * @param [properties] Properties to set
             * @returns TerminalRunsRequest instance
             */
            public static create(properties?: muster.v1.ITerminalRunsRequest): muster.v1.TerminalRunsRequest;

            /**
             * Encodes the specified TerminalRunsRequest message. Does not implicitly {@link muster.v1.TerminalRunsRequest.verify|verify} messages.
             * @param message TerminalRunsRequest message or plain object to encode
             * @param [writer] Writer to encode to
             * @returns Writer
             */
            public static encode(message: muster.v1.ITerminalRunsRequest, writer?: $protobuf.Writer): $protobuf.Writer;

            /**
             * Decodes a TerminalRunsRequest message from the specified reader or buffer.
             * @param reader Reader or buffer to decode from
             * @param [length] Message length if known beforehand
             * @returns TerminalRunsRequest
             * @throws {Error} If the payload is not a reader or valid buffer
             * @throws {$protobuf.util.ProtocolError} If required fields are missing
             */
            public static decode(reader: ($protobuf.Reader|Uint8Array), length?: number): muster.v1.TerminalRunsRequest;

            /**
             * Gets the default type url for TerminalRunsRequest
             * @param [typeUrlPrefix] your custom typeUrlPrefix(default "type.googleapis.com")
             * @returns The default type url
             */
            public static getTypeUrl(typeUrlPrefix?: string): string;
        }

        /** Properties of a TerminalRunList. */
        interface ITerminalRunList {

            /** TerminalRunList runs */
            runs?: (muster.v1.ITerminalRun[]|null);
        }

        /** Represents a TerminalRunList. */
        class TerminalRunList implements ITerminalRunList {

            /**
             * Constructs a new TerminalRunList.
             * @param [properties] Properties to set
             */
            constructor(properties?: muster.v1.ITerminalRunList);

            /** TerminalRunList runs. */
            public runs: muster.v1.ITerminalRun[];

            /**
             * Creates a new TerminalRunList instance using the specified properties.
             * @param [properties] Properties to set
             * @returns TerminalRunList instance
             */
            public static create(properties?: muster.v1.ITerminalRunList): muster.v1.TerminalRunList;

            /**
             * Encodes the specified TerminalRunList message. Does not implicitly {@link muster.v1.TerminalRunList.verify|verify} messages.
             * @param message TerminalRunList message or plain object to encode
             * @param [writer] Writer to encode to
             * @returns Writer
             */
            public static encode(message: muster.v1.ITerminalRunList, writer?: $protobuf.Writer): $protobuf.Writer;

            /**
             * Decodes a TerminalRunList message from the specified reader or buffer.
             * @param reader Reader or buffer to decode from
             * @param [length] Message length if known beforehand
             * @returns TerminalRunList
             * @throws {Error} If the payload is not a reader or valid buffer
             * @throws {$protobuf.util.ProtocolError} If required fields are missing
             */
            public static decode(reader: ($protobuf.Reader|Uint8Array), length?: number): muster.v1.TerminalRunList;

            /**
             * Gets the default type url for TerminalRunList
             * @param [typeUrlPrefix] your custom typeUrlPrefix(default "type.googleapis.com")
             * @returns The default type url
             */
            public static getTypeUrl(typeUrlPrefix?: string): string;
        }

        /** Properties of a TerminalRun. */
        interface ITerminalRun {

            /** TerminalRun id */
            id?: (string|null);

            /** TerminalRun session */
            session?: (string|null);

            /** TerminalRun code */
            code?: (string|null);

            /** TerminalRun language */
            language?: (string|null);

            /** TerminalRun sourceMessage */
            sourceMessage?: (string|null);

            /** TerminalRun cwd */
            cwd?: (string|null);

            /** TerminalRun state */
            state?: (string|null);

            /** TerminalRun output */
            output?: (string|null);

            /** TerminalRun truncated */
            truncated?: (boolean|null);

            /** TerminalRun exitKnown */
            exitKnown?: (boolean|null);

            /** TerminalRun exitCode */
            exitCode?: (number|null);

            /** TerminalRun startedUnix */
            startedUnix?: (number|Long|null);

            /** TerminalRun returnState */
            returnState?: (string|null);

            /** TerminalRun returnOwner */
            returnOwner?: (string|null);

            /** TerminalRun returnReady */
            returnReady?: (boolean|null);
        }

        /** Represents a TerminalRun. */
        class TerminalRun implements ITerminalRun {

            /**
             * Constructs a new TerminalRun.
             * @param [properties] Properties to set
             */
            constructor(properties?: muster.v1.ITerminalRun);

            /** TerminalRun id. */
            public id: string;

            /** TerminalRun session. */
            public session: string;

            /** TerminalRun code. */
            public code: string;

            /** TerminalRun language. */
            public language: string;

            /** TerminalRun sourceMessage. */
            public sourceMessage: string;

            /** TerminalRun cwd. */
            public cwd: string;

            /** TerminalRun state. */
            public state: string;

            /** TerminalRun output. */
            public output: string;

            /** TerminalRun truncated. */
            public truncated: boolean;

            /** TerminalRun exitKnown. */
            public exitKnown: boolean;

            /** TerminalRun exitCode. */
            public exitCode: number;

            /** TerminalRun startedUnix. */
            public startedUnix: (number|Long);

            /** TerminalRun returnState. */
            public returnState: string;

            /** TerminalRun returnOwner. */
            public returnOwner: string;

            /** TerminalRun returnReady. */
            public returnReady: boolean;

            /**
             * Creates a new TerminalRun instance using the specified properties.
             * @param [properties] Properties to set
             * @returns TerminalRun instance
             */
            public static create(properties?: muster.v1.ITerminalRun): muster.v1.TerminalRun;

            /**
             * Encodes the specified TerminalRun message. Does not implicitly {@link muster.v1.TerminalRun.verify|verify} messages.
             * @param message TerminalRun message or plain object to encode
             * @param [writer] Writer to encode to
             * @returns Writer
             */
            public static encode(message: muster.v1.ITerminalRun, writer?: $protobuf.Writer): $protobuf.Writer;

            /**
             * Decodes a TerminalRun message from the specified reader or buffer.
             * @param reader Reader or buffer to decode from
             * @param [length] Message length if known beforehand
             * @returns TerminalRun
             * @throws {Error} If the payload is not a reader or valid buffer
             * @throws {$protobuf.util.ProtocolError} If required fields are missing
             */
            public static decode(reader: ($protobuf.Reader|Uint8Array), length?: number): muster.v1.TerminalRun;

            /**
             * Gets the default type url for TerminalRun
             * @param [typeUrlPrefix] your custom typeUrlPrefix(default "type.googleapis.com")
             * @returns The default type url
             */
            public static getTypeUrl(typeUrlPrefix?: string): string;
        }

        /** Properties of a DevicePresenceRequest. */
        interface IDevicePresenceRequest {

            /** DevicePresenceRequest publicKey */
            publicKey?: (Uint8Array|null);
        }

        /** Represents a DevicePresenceRequest. */
        class DevicePresenceRequest implements IDevicePresenceRequest {

            /**
             * Constructs a new DevicePresenceRequest.
             * @param [properties] Properties to set
             */
            constructor(properties?: muster.v1.IDevicePresenceRequest);

            /** DevicePresenceRequest publicKey. */
            public publicKey: Uint8Array;

            /**
             * Creates a new DevicePresenceRequest instance using the specified properties.
             * @param [properties] Properties to set
             * @returns DevicePresenceRequest instance
             */
            public static create(properties?: muster.v1.IDevicePresenceRequest): muster.v1.DevicePresenceRequest;

            /**
             * Encodes the specified DevicePresenceRequest message. Does not implicitly {@link muster.v1.DevicePresenceRequest.verify|verify} messages.
             * @param message DevicePresenceRequest message or plain object to encode
             * @param [writer] Writer to encode to
             * @returns Writer
             */
            public static encode(message: muster.v1.IDevicePresenceRequest, writer?: $protobuf.Writer): $protobuf.Writer;

            /**
             * Decodes a DevicePresenceRequest message from the specified reader or buffer.
             * @param reader Reader or buffer to decode from
             * @param [length] Message length if known beforehand
             * @returns DevicePresenceRequest
             * @throws {Error} If the payload is not a reader or valid buffer
             * @throws {$protobuf.util.ProtocolError} If required fields are missing
             */
            public static decode(reader: ($protobuf.Reader|Uint8Array), length?: number): muster.v1.DevicePresenceRequest;

            /**
             * Gets the default type url for DevicePresenceRequest
             * @param [typeUrlPrefix] your custom typeUrlPrefix(default "type.googleapis.com")
             * @returns The default type url
             */
            public static getTypeUrl(typeUrlPrefix?: string): string;
        }

        /** Properties of a NetworkPresenceRequest. */
        interface INetworkPresenceRequest {

            /** NetworkPresenceRequest deviceId */
            deviceId?: (string|null);

            /** NetworkPresenceRequest grantLockedControl */
            grantLockedControl?: (boolean|null);

            /** NetworkPresenceRequest revoke */
            revoke?: (boolean|null);
        }

        /** Represents a NetworkPresenceRequest. */
        class NetworkPresenceRequest implements INetworkPresenceRequest {

            /**
             * Constructs a new NetworkPresenceRequest.
             * @param [properties] Properties to set
             */
            constructor(properties?: muster.v1.INetworkPresenceRequest);

            /** NetworkPresenceRequest deviceId. */
            public deviceId: string;

            /** NetworkPresenceRequest grantLockedControl. */
            public grantLockedControl: boolean;

            /** NetworkPresenceRequest revoke. */
            public revoke: boolean;

            /**
             * Creates a new NetworkPresenceRequest instance using the specified properties.
             * @param [properties] Properties to set
             * @returns NetworkPresenceRequest instance
             */
            public static create(properties?: muster.v1.INetworkPresenceRequest): muster.v1.NetworkPresenceRequest;

            /**
             * Encodes the specified NetworkPresenceRequest message. Does not implicitly {@link muster.v1.NetworkPresenceRequest.verify|verify} messages.
             * @param message NetworkPresenceRequest message or plain object to encode
             * @param [writer] Writer to encode to
             * @returns Writer
             */
            public static encode(message: muster.v1.INetworkPresenceRequest, writer?: $protobuf.Writer): $protobuf.Writer;

            /**
             * Decodes a NetworkPresenceRequest message from the specified reader or buffer.
             * @param reader Reader or buffer to decode from
             * @param [length] Message length if known beforehand
             * @returns NetworkPresenceRequest
             * @throws {Error} If the payload is not a reader or valid buffer
             * @throws {$protobuf.util.ProtocolError} If required fields are missing
             */
            public static decode(reader: ($protobuf.Reader|Uint8Array), length?: number): muster.v1.NetworkPresenceRequest;

            /**
             * Gets the default type url for NetworkPresenceRequest
             * @param [typeUrlPrefix] your custom typeUrlPrefix(default "type.googleapis.com")
             * @returns The default type url
             */
            public static getTypeUrl(typeUrlPrefix?: string): string;
        }

        /** Properties of a PresenceEnrollment. */
        interface IPresenceEnrollment {

            /** PresenceEnrollment binding */
            binding?: (Uint8Array|null);

            /** PresenceEnrollment rosterEntries */
            rosterEntries?: (Uint8Array[]|null);
        }

        /** Represents a PresenceEnrollment. */
        class PresenceEnrollment implements IPresenceEnrollment {

            /**
             * Constructs a new PresenceEnrollment.
             * @param [properties] Properties to set
             */
            constructor(properties?: muster.v1.IPresenceEnrollment);

            /** PresenceEnrollment binding. */
            public binding: Uint8Array;

            /** PresenceEnrollment rosterEntries. */
            public rosterEntries: Uint8Array[];

            /**
             * Creates a new PresenceEnrollment instance using the specified properties.
             * @param [properties] Properties to set
             * @returns PresenceEnrollment instance
             */
            public static create(properties?: muster.v1.IPresenceEnrollment): muster.v1.PresenceEnrollment;

            /**
             * Encodes the specified PresenceEnrollment message. Does not implicitly {@link muster.v1.PresenceEnrollment.verify|verify} messages.
             * @param message PresenceEnrollment message or plain object to encode
             * @param [writer] Writer to encode to
             * @returns Writer
             */
            public static encode(message: muster.v1.IPresenceEnrollment, writer?: $protobuf.Writer): $protobuf.Writer;

            /**
             * Decodes a PresenceEnrollment message from the specified reader or buffer.
             * @param reader Reader or buffer to decode from
             * @param [length] Message length if known beforehand
             * @returns PresenceEnrollment
             * @throws {Error} If the payload is not a reader or valid buffer
             * @throws {$protobuf.util.ProtocolError} If required fields are missing
             */
            public static decode(reader: ($protobuf.Reader|Uint8Array), length?: number): muster.v1.PresenceEnrollment;

            /**
             * Gets the default type url for PresenceEnrollment
             * @param [typeUrlPrefix] your custom typeUrlPrefix(default "type.googleapis.com")
             * @returns The default type url
             */
            public static getTypeUrl(typeUrlPrefix?: string): string;
        }

        /** Properties of a DeviceInstallPresenceRequest. */
        interface IDeviceInstallPresenceRequest {

            /** DeviceInstallPresenceRequest enrollment */
            enrollment?: (muster.v1.IPresenceEnrollment|null);
        }

        /** Represents a DeviceInstallPresenceRequest. */
        class DeviceInstallPresenceRequest implements IDeviceInstallPresenceRequest {

            /**
             * Constructs a new DeviceInstallPresenceRequest.
             * @param [properties] Properties to set
             */
            constructor(properties?: muster.v1.IDeviceInstallPresenceRequest);

            /** DeviceInstallPresenceRequest enrollment. */
            public enrollment?: (muster.v1.IPresenceEnrollment|null);

            /**
             * Creates a new DeviceInstallPresenceRequest instance using the specified properties.
             * @param [properties] Properties to set
             * @returns DeviceInstallPresenceRequest instance
             */
            public static create(properties?: muster.v1.IDeviceInstallPresenceRequest): muster.v1.DeviceInstallPresenceRequest;

            /**
             * Encodes the specified DeviceInstallPresenceRequest message. Does not implicitly {@link muster.v1.DeviceInstallPresenceRequest.verify|verify} messages.
             * @param message DeviceInstallPresenceRequest message or plain object to encode
             * @param [writer] Writer to encode to
             * @returns Writer
             */
            public static encode(message: muster.v1.IDeviceInstallPresenceRequest, writer?: $protobuf.Writer): $protobuf.Writer;

            /**
             * Decodes a DeviceInstallPresenceRequest message from the specified reader or buffer.
             * @param reader Reader or buffer to decode from
             * @param [length] Message length if known beforehand
             * @returns DeviceInstallPresenceRequest
             * @throws {Error} If the payload is not a reader or valid buffer
             * @throws {$protobuf.util.ProtocolError} If required fields are missing
             */
            public static decode(reader: ($protobuf.Reader|Uint8Array), length?: number): muster.v1.DeviceInstallPresenceRequest;

            /**
             * Gets the default type url for DeviceInstallPresenceRequest
             * @param [typeUrlPrefix] your custom typeUrlPrefix(default "type.googleapis.com")
             * @returns The default type url
             */
            public static getTypeUrl(typeUrlPrefix?: string): string;
        }

        /** Properties of a PresenceInfo. */
        interface IPresenceInfo {

            /** PresenceInfo publicKey */
            publicKey?: (Uint8Array|null);

            /** PresenceInfo enrollment */
            enrollment?: (muster.v1.IPresenceEnrollment|null);

            /** PresenceInfo enrolled */
            enrolled?: (boolean|null);
        }

        /** Represents a PresenceInfo. */
        class PresenceInfo implements IPresenceInfo {

            /**
             * Constructs a new PresenceInfo.
             * @param [properties] Properties to set
             */
            constructor(properties?: muster.v1.IPresenceInfo);

            /** PresenceInfo publicKey. */
            public publicKey: Uint8Array;

            /** PresenceInfo enrollment. */
            public enrollment?: (muster.v1.IPresenceEnrollment|null);

            /** PresenceInfo enrolled. */
            public enrolled: boolean;

            /**
             * Creates a new PresenceInfo instance using the specified properties.
             * @param [properties] Properties to set
             * @returns PresenceInfo instance
             */
            public static create(properties?: muster.v1.IPresenceInfo): muster.v1.PresenceInfo;

            /**
             * Encodes the specified PresenceInfo message. Does not implicitly {@link muster.v1.PresenceInfo.verify|verify} messages.
             * @param message PresenceInfo message or plain object to encode
             * @param [writer] Writer to encode to
             * @returns Writer
             */
            public static encode(message: muster.v1.IPresenceInfo, writer?: $protobuf.Writer): $protobuf.Writer;

            /**
             * Decodes a PresenceInfo message from the specified reader or buffer.
             * @param reader Reader or buffer to decode from
             * @param [length] Message length if known beforehand
             * @returns PresenceInfo
             * @throws {Error} If the payload is not a reader or valid buffer
             * @throws {$protobuf.util.ProtocolError} If required fields are missing
             */
            public static decode(reader: ($protobuf.Reader|Uint8Array), length?: number): muster.v1.PresenceInfo;

            /**
             * Gets the default type url for PresenceInfo
             * @param [typeUrlPrefix] your custom typeUrlPrefix(default "type.googleapis.com")
             * @returns The default type url
             */
            public static getTypeUrl(typeUrlPrefix?: string): string;
        }

        /** Properties of a MulticaMutation. */
        interface IMulticaMutation {

            /** MulticaMutation opId */
            opId?: (string|null);

            /** MulticaMutation workspaceId */
            workspaceId?: (string|null);

            /** MulticaMutation agent */
            agent?: (muster.v1.IMulticaAgentEdit|null);

            /** MulticaMutation issue */
            issue?: (muster.v1.IMulticaIssueEdit|null);

            /** MulticaMutation issueAction */
            issueAction?: (muster.v1.IMulticaIssueAction|null);
        }

        /** Represents a MulticaMutation. */
        class MulticaMutation implements IMulticaMutation {

            /**
             * Constructs a new MulticaMutation.
             * @param [properties] Properties to set
             */
            constructor(properties?: muster.v1.IMulticaMutation);

            /** MulticaMutation opId. */
            public opId: string;

            /** MulticaMutation workspaceId. */
            public workspaceId: string;

            /** MulticaMutation agent. */
            public agent?: (muster.v1.IMulticaAgentEdit|null);

            /** MulticaMutation issue. */
            public issue?: (muster.v1.IMulticaIssueEdit|null);

            /** MulticaMutation issueAction. */
            public issueAction?: (muster.v1.IMulticaIssueAction|null);

            /** MulticaMutation action. */
            public action?: ("agent"|"issue"|"issueAction");

            /**
             * Creates a new MulticaMutation instance using the specified properties.
             * @param [properties] Properties to set
             * @returns MulticaMutation instance
             */
            public static create(properties?: muster.v1.IMulticaMutation): muster.v1.MulticaMutation;

            /**
             * Encodes the specified MulticaMutation message. Does not implicitly {@link muster.v1.MulticaMutation.verify|verify} messages.
             * @param message MulticaMutation message or plain object to encode
             * @param [writer] Writer to encode to
             * @returns Writer
             */
            public static encode(message: muster.v1.IMulticaMutation, writer?: $protobuf.Writer): $protobuf.Writer;

            /**
             * Decodes a MulticaMutation message from the specified reader or buffer.
             * @param reader Reader or buffer to decode from
             * @param [length] Message length if known beforehand
             * @returns MulticaMutation
             * @throws {Error} If the payload is not a reader or valid buffer
             * @throws {$protobuf.util.ProtocolError} If required fields are missing
             */
            public static decode(reader: ($protobuf.Reader|Uint8Array), length?: number): muster.v1.MulticaMutation;

            /**
             * Gets the default type url for MulticaMutation
             * @param [typeUrlPrefix] your custom typeUrlPrefix(default "type.googleapis.com")
             * @returns The default type url
             */
            public static getTypeUrl(typeUrlPrefix?: string): string;
        }

        /** Properties of a MulticaAgentEdit. */
        interface IMulticaAgentEdit {

            /** MulticaAgentEdit id */
            id?: (string|null);

            /** MulticaAgentEdit revision */
            revision?: (string|null);

            /** MulticaAgentEdit name */
            name?: (string|null);

            /** MulticaAgentEdit description */
            description?: (string|null);

            /** MulticaAgentEdit instructions */
            instructions?: (string|null);

            /** MulticaAgentEdit model */
            model?: (string|null);

            /** MulticaAgentEdit maxConcurrentTasks */
            maxConcurrentTasks?: (number|null);
        }

        /** Represents a MulticaAgentEdit. */
        class MulticaAgentEdit implements IMulticaAgentEdit {

            /**
             * Constructs a new MulticaAgentEdit.
             * @param [properties] Properties to set
             */
            constructor(properties?: muster.v1.IMulticaAgentEdit);

            /** MulticaAgentEdit id. */
            public id: string;

            /** MulticaAgentEdit revision. */
            public revision: string;

            /** MulticaAgentEdit name. */
            public name: string;

            /** MulticaAgentEdit description. */
            public description: string;

            /** MulticaAgentEdit instructions. */
            public instructions: string;

            /** MulticaAgentEdit model. */
            public model: string;

            /** MulticaAgentEdit maxConcurrentTasks. */
            public maxConcurrentTasks: number;

            /**
             * Creates a new MulticaAgentEdit instance using the specified properties.
             * @param [properties] Properties to set
             * @returns MulticaAgentEdit instance
             */
            public static create(properties?: muster.v1.IMulticaAgentEdit): muster.v1.MulticaAgentEdit;

            /**
             * Encodes the specified MulticaAgentEdit message. Does not implicitly {@link muster.v1.MulticaAgentEdit.verify|verify} messages.
             * @param message MulticaAgentEdit message or plain object to encode
             * @param [writer] Writer to encode to
             * @returns Writer
             */
            public static encode(message: muster.v1.IMulticaAgentEdit, writer?: $protobuf.Writer): $protobuf.Writer;

            /**
             * Decodes a MulticaAgentEdit message from the specified reader or buffer.
             * @param reader Reader or buffer to decode from
             * @param [length] Message length if known beforehand
             * @returns MulticaAgentEdit
             * @throws {Error} If the payload is not a reader or valid buffer
             * @throws {$protobuf.util.ProtocolError} If required fields are missing
             */
            public static decode(reader: ($protobuf.Reader|Uint8Array), length?: number): muster.v1.MulticaAgentEdit;

            /**
             * Gets the default type url for MulticaAgentEdit
             * @param [typeUrlPrefix] your custom typeUrlPrefix(default "type.googleapis.com")
             * @returns The default type url
             */
            public static getTypeUrl(typeUrlPrefix?: string): string;
        }

        /** Properties of a MulticaIssueEdit. */
        interface IMulticaIssueEdit {

            /** MulticaIssueEdit id */
            id?: (string|null);

            /** MulticaIssueEdit revision */
            revision?: (string|null);

            /** MulticaIssueEdit title */
            title?: (string|null);

            /** MulticaIssueEdit description */
            description?: (string|null);
        }

        /** Represents a MulticaIssueEdit. */
        class MulticaIssueEdit implements IMulticaIssueEdit {

            /**
             * Constructs a new MulticaIssueEdit.
             * @param [properties] Properties to set
             */
            constructor(properties?: muster.v1.IMulticaIssueEdit);

            /** MulticaIssueEdit id. */
            public id: string;

            /** MulticaIssueEdit revision. */
            public revision: string;

            /** MulticaIssueEdit title. */
            public title: string;

            /** MulticaIssueEdit description. */
            public description: string;

            /**
             * Creates a new MulticaIssueEdit instance using the specified properties.
             * @param [properties] Properties to set
             * @returns MulticaIssueEdit instance
             */
            public static create(properties?: muster.v1.IMulticaIssueEdit): muster.v1.MulticaIssueEdit;

            /**
             * Encodes the specified MulticaIssueEdit message. Does not implicitly {@link muster.v1.MulticaIssueEdit.verify|verify} messages.
             * @param message MulticaIssueEdit message or plain object to encode
             * @param [writer] Writer to encode to
             * @returns Writer
             */
            public static encode(message: muster.v1.IMulticaIssueEdit, writer?: $protobuf.Writer): $protobuf.Writer;

            /**
             * Decodes a MulticaIssueEdit message from the specified reader or buffer.
             * @param reader Reader or buffer to decode from
             * @param [length] Message length if known beforehand
             * @returns MulticaIssueEdit
             * @throws {Error} If the payload is not a reader or valid buffer
             * @throws {$protobuf.util.ProtocolError} If required fields are missing
             */
            public static decode(reader: ($protobuf.Reader|Uint8Array), length?: number): muster.v1.MulticaIssueEdit;

            /**
             * Gets the default type url for MulticaIssueEdit
             * @param [typeUrlPrefix] your custom typeUrlPrefix(default "type.googleapis.com")
             * @returns The default type url
             */
            public static getTypeUrl(typeUrlPrefix?: string): string;
        }

        /** Properties of a MulticaIssueAction. */
        interface IMulticaIssueAction {

            /** MulticaIssueAction kind */
            kind?: (muster.v1.MulticaIssueAction.Kind|null);

            /** MulticaIssueAction id */
            id?: (string|null);

            /** MulticaIssueAction revision */
            revision?: (string|null);

            /** MulticaIssueAction value */
            value?: (string|null);
        }

        /** Represents a MulticaIssueAction. */
        class MulticaIssueAction implements IMulticaIssueAction {

            /**
             * Constructs a new MulticaIssueAction.
             * @param [properties] Properties to set
             */
            constructor(properties?: muster.v1.IMulticaIssueAction);

            /** MulticaIssueAction kind. */
            public kind: muster.v1.MulticaIssueAction.Kind;

            /** MulticaIssueAction id. */
            public id: string;

            /** MulticaIssueAction revision. */
            public revision: string;

            /** MulticaIssueAction value. */
            public value: string;

            /**
             * Creates a new MulticaIssueAction instance using the specified properties.
             * @param [properties] Properties to set
             * @returns MulticaIssueAction instance
             */
            public static create(properties?: muster.v1.IMulticaIssueAction): muster.v1.MulticaIssueAction;

            /**
             * Encodes the specified MulticaIssueAction message. Does not implicitly {@link muster.v1.MulticaIssueAction.verify|verify} messages.
             * @param message MulticaIssueAction message or plain object to encode
             * @param [writer] Writer to encode to
             * @returns Writer
             */
            public static encode(message: muster.v1.IMulticaIssueAction, writer?: $protobuf.Writer): $protobuf.Writer;

            /**
             * Decodes a MulticaIssueAction message from the specified reader or buffer.
             * @param reader Reader or buffer to decode from
             * @param [length] Message length if known beforehand
             * @returns MulticaIssueAction
             * @throws {Error} If the payload is not a reader or valid buffer
             * @throws {$protobuf.util.ProtocolError} If required fields are missing
             */
            public static decode(reader: ($protobuf.Reader|Uint8Array), length?: number): muster.v1.MulticaIssueAction;

            /**
             * Gets the default type url for MulticaIssueAction
             * @param [typeUrlPrefix] your custom typeUrlPrefix(default "type.googleapis.com")
             * @returns The default type url
             */
            public static getTypeUrl(typeUrlPrefix?: string): string;
        }

        namespace MulticaIssueAction {

            /** Kind enum. */
            enum Kind {
                UNSPECIFIED = 0,
                ASSIGN = 1,
                STATUS = 2,
                COMMENT = 3,
                RERUN = 4,
                CANCEL = 5,
                CREATE_DSH_SESSION = 6,
                RESUME_DSH_SESSION = 7
            }
        }

        /** Properties of a MulticaServiceRequest. */
        interface IMulticaServiceRequest {

            /** MulticaServiceRequest action */
            action?: (muster.v1.MulticaServiceRequest.Action|null);

            /** MulticaServiceRequest offered */
            offered?: (boolean|null);

            /** MulticaServiceRequest workspaces */
            workspaces?: (string[]|null);
        }

        /** Represents a MulticaServiceRequest. */
        class MulticaServiceRequest implements IMulticaServiceRequest {

            /**
             * Constructs a new MulticaServiceRequest.
             * @param [properties] Properties to set
             */
            constructor(properties?: muster.v1.IMulticaServiceRequest);

            /** MulticaServiceRequest action. */
            public action: muster.v1.MulticaServiceRequest.Action;

            /** MulticaServiceRequest offered. */
            public offered: boolean;

            /** MulticaServiceRequest workspaces. */
            public workspaces: string[];

            /**
             * Creates a new MulticaServiceRequest instance using the specified properties.
             * @param [properties] Properties to set
             * @returns MulticaServiceRequest instance
             */
            public static create(properties?: muster.v1.IMulticaServiceRequest): muster.v1.MulticaServiceRequest;

            /**
             * Encodes the specified MulticaServiceRequest message. Does not implicitly {@link muster.v1.MulticaServiceRequest.verify|verify} messages.
             * @param message MulticaServiceRequest message or plain object to encode
             * @param [writer] Writer to encode to
             * @returns Writer
             */
            public static encode(message: muster.v1.IMulticaServiceRequest, writer?: $protobuf.Writer): $protobuf.Writer;

            /**
             * Decodes a MulticaServiceRequest message from the specified reader or buffer.
             * @param reader Reader or buffer to decode from
             * @param [length] Message length if known beforehand
             * @returns MulticaServiceRequest
             * @throws {Error} If the payload is not a reader or valid buffer
             * @throws {$protobuf.util.ProtocolError} If required fields are missing
             */
            public static decode(reader: ($protobuf.Reader|Uint8Array), length?: number): muster.v1.MulticaServiceRequest;

            /**
             * Gets the default type url for MulticaServiceRequest
             * @param [typeUrlPrefix] your custom typeUrlPrefix(default "type.googleapis.com")
             * @returns The default type url
             */
            public static getTypeUrl(typeUrlPrefix?: string): string;
        }

        namespace MulticaServiceRequest {

            /** Action enum. */
            enum Action {
                GET = 0,
                SAVE = 1
            }
        }

        /** Properties of a MulticaService. */
        interface IMulticaService {

            /** MulticaService version */
            version?: (number|null);

            /** MulticaService offered */
            offered?: (boolean|null);

            /** MulticaService canView */
            canView?: (boolean|null);

            /** MulticaService canControl */
            canControl?: (boolean|null);

            /** MulticaService canManage */
            canManage?: (boolean|null);

            /** MulticaService workspaces */
            workspaces?: (string[]|null);

            /** MulticaService message */
            message?: (string|null);
        }

        /** Represents a MulticaService. */
        class MulticaService implements IMulticaService {

            /**
             * Constructs a new MulticaService.
             * @param [properties] Properties to set
             */
            constructor(properties?: muster.v1.IMulticaService);

            /** MulticaService version. */
            public version: number;

            /** MulticaService offered. */
            public offered: boolean;

            /** MulticaService canView. */
            public canView: boolean;

            /** MulticaService canControl. */
            public canControl: boolean;

            /** MulticaService canManage. */
            public canManage: boolean;

            /** MulticaService workspaces. */
            public workspaces: string[];

            /** MulticaService message. */
            public message: string;

            /**
             * Creates a new MulticaService instance using the specified properties.
             * @param [properties] Properties to set
             * @returns MulticaService instance
             */
            public static create(properties?: muster.v1.IMulticaService): muster.v1.MulticaService;

            /**
             * Encodes the specified MulticaService message. Does not implicitly {@link muster.v1.MulticaService.verify|verify} messages.
             * @param message MulticaService message or plain object to encode
             * @param [writer] Writer to encode to
             * @returns Writer
             */
            public static encode(message: muster.v1.IMulticaService, writer?: $protobuf.Writer): $protobuf.Writer;

            /**
             * Decodes a MulticaService message from the specified reader or buffer.
             * @param reader Reader or buffer to decode from
             * @param [length] Message length if known beforehand
             * @returns MulticaService
             * @throws {Error} If the payload is not a reader or valid buffer
             * @throws {$protobuf.util.ProtocolError} If required fields are missing
             */
            public static decode(reader: ($protobuf.Reader|Uint8Array), length?: number): muster.v1.MulticaService;

            /**
             * Gets the default type url for MulticaService
             * @param [typeUrlPrefix] your custom typeUrlPrefix(default "type.googleapis.com")
             * @returns The default type url
             */
            public static getTypeUrl(typeUrlPrefix?: string): string;
        }

        /** Properties of a MulticaRequest. */
        interface IMulticaRequest {

            /** MulticaRequest action */
            action?: (muster.v1.MulticaRequest.Action|null);

            /** MulticaRequest dataDir */
            dataDir?: (string|null);

            /** MulticaRequest installerUrl */
            installerUrl?: (string|null);

            /** MulticaRequest serverUrl */
            serverUrl?: (string|null);

            /** MulticaRequest appUrl */
            appUrl?: (string|null);

            /** MulticaRequest keepAlive */
            keepAlive?: (boolean|null);

            /** MulticaRequest containerName */
            containerName?: (string|null);

            /** MulticaRequest route */
            route?: (muster.v1.IMulticaRoute|null);
        }

        /** Represents a MulticaRequest. */
        class MulticaRequest implements IMulticaRequest {

            /**
             * Constructs a new MulticaRequest.
             * @param [properties] Properties to set
             */
            constructor(properties?: muster.v1.IMulticaRequest);

            /** MulticaRequest action. */
            public action: muster.v1.MulticaRequest.Action;

            /** MulticaRequest dataDir. */
            public dataDir: string;

            /** MulticaRequest installerUrl. */
            public installerUrl: string;

            /** MulticaRequest serverUrl. */
            public serverUrl: string;

            /** MulticaRequest appUrl. */
            public appUrl: string;

            /** MulticaRequest keepAlive. */
            public keepAlive: boolean;

            /** MulticaRequest containerName. */
            public containerName: string;

            /** MulticaRequest route. */
            public route?: (muster.v1.IMulticaRoute|null);

            /**
             * Creates a new MulticaRequest instance using the specified properties.
             * @param [properties] Properties to set
             * @returns MulticaRequest instance
             */
            public static create(properties?: muster.v1.IMulticaRequest): muster.v1.MulticaRequest;

            /**
             * Encodes the specified MulticaRequest message. Does not implicitly {@link muster.v1.MulticaRequest.verify|verify} messages.
             * @param message MulticaRequest message or plain object to encode
             * @param [writer] Writer to encode to
             * @returns Writer
             */
            public static encode(message: muster.v1.IMulticaRequest, writer?: $protobuf.Writer): $protobuf.Writer;

            /**
             * Decodes a MulticaRequest message from the specified reader or buffer.
             * @param reader Reader or buffer to decode from
             * @param [length] Message length if known beforehand
             * @returns MulticaRequest
             * @throws {Error} If the payload is not a reader or valid buffer
             * @throws {$protobuf.util.ProtocolError} If required fields are missing
             */
            public static decode(reader: ($protobuf.Reader|Uint8Array), length?: number): muster.v1.MulticaRequest;

            /**
             * Gets the default type url for MulticaRequest
             * @param [typeUrlPrefix] your custom typeUrlPrefix(default "type.googleapis.com")
             * @returns The default type url
             */
            public static getTypeUrl(typeUrlPrefix?: string): string;
        }

        namespace MulticaRequest {

            /** Action enum. */
            enum Action {
                CHECK = 0,
                SAVE = 1,
                INSTALL = 2,
                PROGRESS = 3,
                ROUTE = 4
            }
        }

        /** Properties of a MulticaRoute. */
        interface IMulticaRoute {

            /** MulticaRoute provider */
            provider?: (string|null);

            /** MulticaRoute kind */
            kind?: (muster.v1.MulticaRoute.Kind|null);

            /** MulticaRoute catbossModel */
            catbossModel?: (string|null);

            /** MulticaRoute customPath */
            customPath?: (string|null);
        }

        /** Represents a MulticaRoute. */
        class MulticaRoute implements IMulticaRoute {

            /**
             * Constructs a new MulticaRoute.
             * @param [properties] Properties to set
             */
            constructor(properties?: muster.v1.IMulticaRoute);

            /** MulticaRoute provider. */
            public provider: string;

            /** MulticaRoute kind. */
            public kind: muster.v1.MulticaRoute.Kind;

            /** MulticaRoute catbossModel. */
            public catbossModel: string;

            /** MulticaRoute customPath. */
            public customPath: string;

            /**
             * Creates a new MulticaRoute instance using the specified properties.
             * @param [properties] Properties to set
             * @returns MulticaRoute instance
             */
            public static create(properties?: muster.v1.IMulticaRoute): muster.v1.MulticaRoute;

            /**
             * Encodes the specified MulticaRoute message. Does not implicitly {@link muster.v1.MulticaRoute.verify|verify} messages.
             * @param message MulticaRoute message or plain object to encode
             * @param [writer] Writer to encode to
             * @returns Writer
             */
            public static encode(message: muster.v1.IMulticaRoute, writer?: $protobuf.Writer): $protobuf.Writer;

            /**
             * Decodes a MulticaRoute message from the specified reader or buffer.
             * @param reader Reader or buffer to decode from
             * @param [length] Message length if known beforehand
             * @returns MulticaRoute
             * @throws {Error} If the payload is not a reader or valid buffer
             * @throws {$protobuf.util.ProtocolError} If required fields are missing
             */
            public static decode(reader: ($protobuf.Reader|Uint8Array), length?: number): muster.v1.MulticaRoute;

            /**
             * Gets the default type url for MulticaRoute
             * @param [typeUrlPrefix] your custom typeUrlPrefix(default "type.googleapis.com")
             * @returns The default type url
             */
            public static getTypeUrl(typeUrlPrefix?: string): string;
        }

        namespace MulticaRoute {

            /** Kind enum. */
            enum Kind {
                AUTO = 0,
                DESKTOP = 1,
                CLI = 2,
                ORCA = 3,
                CATBOSS = 4,
                CUSTOM = 5
            }
        }

        /** Properties of a MulticaRouteChoice. */
        interface IMulticaRouteChoice {

            /** MulticaRouteChoice kind */
            kind?: (muster.v1.MulticaRoute.Kind|null);

            /** MulticaRouteChoice title */
            title?: (string|null);

            /** MulticaRouteChoice available */
            available?: (boolean|null);

            /** MulticaRouteChoice detail */
            detail?: (string|null);
        }

        /** Represents a MulticaRouteChoice. */
        class MulticaRouteChoice implements IMulticaRouteChoice {

            /**
             * Constructs a new MulticaRouteChoice.
             * @param [properties] Properties to set
             */
            constructor(properties?: muster.v1.IMulticaRouteChoice);

            /** MulticaRouteChoice kind. */
            public kind: muster.v1.MulticaRoute.Kind;

            /** MulticaRouteChoice title. */
            public title: string;

            /** MulticaRouteChoice available. */
            public available: boolean;

            /** MulticaRouteChoice detail. */
            public detail: string;

            /**
             * Creates a new MulticaRouteChoice instance using the specified properties.
             * @param [properties] Properties to set
             * @returns MulticaRouteChoice instance
             */
            public static create(properties?: muster.v1.IMulticaRouteChoice): muster.v1.MulticaRouteChoice;

            /**
             * Encodes the specified MulticaRouteChoice message. Does not implicitly {@link muster.v1.MulticaRouteChoice.verify|verify} messages.
             * @param message MulticaRouteChoice message or plain object to encode
             * @param [writer] Writer to encode to
             * @returns Writer
             */
            public static encode(message: muster.v1.IMulticaRouteChoice, writer?: $protobuf.Writer): $protobuf.Writer;

            /**
             * Decodes a MulticaRouteChoice message from the specified reader or buffer.
             * @param reader Reader or buffer to decode from
             * @param [length] Message length if known beforehand
             * @returns MulticaRouteChoice
             * @throws {Error} If the payload is not a reader or valid buffer
             * @throws {$protobuf.util.ProtocolError} If required fields are missing
             */
            public static decode(reader: ($protobuf.Reader|Uint8Array), length?: number): muster.v1.MulticaRouteChoice;

            /**
             * Gets the default type url for MulticaRouteChoice
             * @param [typeUrlPrefix] your custom typeUrlPrefix(default "type.googleapis.com")
             * @returns The default type url
             */
            public static getTypeUrl(typeUrlPrefix?: string): string;
        }

        /** Properties of a MulticaRouteStatus. */
        interface IMulticaRouteStatus {

            /** MulticaRouteStatus provider */
            provider?: (string|null);

            /** MulticaRouteStatus title */
            title?: (string|null);

            /** MulticaRouteStatus route */
            route?: (muster.v1.IMulticaRoute|null);

            /** MulticaRouteStatus choices */
            choices?: (muster.v1.IMulticaRouteChoice[]|null);

            /** MulticaRouteStatus effective */
            effective?: (string|null);

            /** MulticaRouteStatus message */
            message?: (string|null);
        }

        /** Represents a MulticaRouteStatus. */
        class MulticaRouteStatus implements IMulticaRouteStatus {

            /**
             * Constructs a new MulticaRouteStatus.
             * @param [properties] Properties to set
             */
            constructor(properties?: muster.v1.IMulticaRouteStatus);

            /** MulticaRouteStatus provider. */
            public provider: string;

            /** MulticaRouteStatus title. */
            public title: string;

            /** MulticaRouteStatus route. */
            public route?: (muster.v1.IMulticaRoute|null);

            /** MulticaRouteStatus choices. */
            public choices: muster.v1.IMulticaRouteChoice[];

            /** MulticaRouteStatus effective. */
            public effective: string;

            /** MulticaRouteStatus message. */
            public message: string;

            /**
             * Creates a new MulticaRouteStatus instance using the specified properties.
             * @param [properties] Properties to set
             * @returns MulticaRouteStatus instance
             */
            public static create(properties?: muster.v1.IMulticaRouteStatus): muster.v1.MulticaRouteStatus;

            /**
             * Encodes the specified MulticaRouteStatus message. Does not implicitly {@link muster.v1.MulticaRouteStatus.verify|verify} messages.
             * @param message MulticaRouteStatus message or plain object to encode
             * @param [writer] Writer to encode to
             * @returns Writer
             */
            public static encode(message: muster.v1.IMulticaRouteStatus, writer?: $protobuf.Writer): $protobuf.Writer;

            /**
             * Decodes a MulticaRouteStatus message from the specified reader or buffer.
             * @param reader Reader or buffer to decode from
             * @param [length] Message length if known beforehand
             * @returns MulticaRouteStatus
             * @throws {Error} If the payload is not a reader or valid buffer
             * @throws {$protobuf.util.ProtocolError} If required fields are missing
             */
            public static decode(reader: ($protobuf.Reader|Uint8Array), length?: number): muster.v1.MulticaRouteStatus;

            /**
             * Gets the default type url for MulticaRouteStatus
             * @param [typeUrlPrefix] your custom typeUrlPrefix(default "type.googleapis.com")
             * @returns The default type url
             */
            public static getTypeUrl(typeUrlPrefix?: string): string;
        }

        /** Properties of a MulticaStatus. */
        interface IMulticaStatus {

            /** MulticaStatus supported */
            supported?: (boolean|null);

            /** MulticaStatus installed */
            installed?: (boolean|null);

            /** MulticaStatus running */
            running?: (boolean|null);

            /** MulticaStatus dataDir */
            dataDir?: (string|null);

            /** MulticaStatus installerUrl */
            installerUrl?: (string|null);

            /** MulticaStatus serverUrl */
            serverUrl?: (string|null);

            /** MulticaStatus appUrl */
            appUrl?: (string|null);

            /** MulticaStatus keepAlive */
            keepAlive?: (boolean|null);

            /** MulticaStatus containerName */
            containerName?: (string|null);

            /** MulticaStatus message */
            message?: (string|null);

            /** MulticaStatus loginCommand */
            loginCommand?: (string|null);

            /** MulticaStatus busy */
            busy?: (boolean|null);

            /** MulticaStatus installation */
            installation?: (muster.v1.IMulticaInstallation|null);

            /** MulticaStatus migrationRequired */
            migrationRequired?: (boolean|null);

            /** MulticaStatus version */
            version?: (string|null);

            /** MulticaStatus routes */
            routes?: (muster.v1.IMulticaRouteStatus[]|null);
        }

        /** Represents a MulticaStatus. */
        class MulticaStatus implements IMulticaStatus {

            /**
             * Constructs a new MulticaStatus.
             * @param [properties] Properties to set
             */
            constructor(properties?: muster.v1.IMulticaStatus);

            /** MulticaStatus supported. */
            public supported: boolean;

            /** MulticaStatus installed. */
            public installed: boolean;

            /** MulticaStatus running. */
            public running: boolean;

            /** MulticaStatus dataDir. */
            public dataDir: string;

            /** MulticaStatus installerUrl. */
            public installerUrl: string;

            /** MulticaStatus serverUrl. */
            public serverUrl: string;

            /** MulticaStatus appUrl. */
            public appUrl: string;

            /** MulticaStatus keepAlive. */
            public keepAlive: boolean;

            /** MulticaStatus containerName. */
            public containerName: string;

            /** MulticaStatus message. */
            public message: string;

            /** MulticaStatus loginCommand. */
            public loginCommand: string;

            /** MulticaStatus busy. */
            public busy: boolean;

            /** MulticaStatus installation. */
            public installation?: (muster.v1.IMulticaInstallation|null);

            /** MulticaStatus migrationRequired. */
            public migrationRequired: boolean;

            /** MulticaStatus version. */
            public version: string;

            /** MulticaStatus routes. */
            public routes: muster.v1.IMulticaRouteStatus[];

            /**
             * Creates a new MulticaStatus instance using the specified properties.
             * @param [properties] Properties to set
             * @returns MulticaStatus instance
             */
            public static create(properties?: muster.v1.IMulticaStatus): muster.v1.MulticaStatus;

            /**
             * Encodes the specified MulticaStatus message. Does not implicitly {@link muster.v1.MulticaStatus.verify|verify} messages.
             * @param message MulticaStatus message or plain object to encode
             * @param [writer] Writer to encode to
             * @returns Writer
             */
            public static encode(message: muster.v1.IMulticaStatus, writer?: $protobuf.Writer): $protobuf.Writer;

            /**
             * Decodes a MulticaStatus message from the specified reader or buffer.
             * @param reader Reader or buffer to decode from
             * @param [length] Message length if known beforehand
             * @returns MulticaStatus
             * @throws {Error} If the payload is not a reader or valid buffer
             * @throws {$protobuf.util.ProtocolError} If required fields are missing
             */
            public static decode(reader: ($protobuf.Reader|Uint8Array), length?: number): muster.v1.MulticaStatus;

            /**
             * Gets the default type url for MulticaStatus
             * @param [typeUrlPrefix] your custom typeUrlPrefix(default "type.googleapis.com")
             * @returns The default type url
             */
            public static getTypeUrl(typeUrlPrefix?: string): string;
        }

        /** Properties of a MulticaInstallation. */
        interface IMulticaInstallation {

            /** MulticaInstallation busy */
            busy?: (boolean|null);

            /** MulticaInstallation finished */
            finished?: (boolean|null);

            /** MulticaInstallation succeeded */
            succeeded?: (boolean|null);

            /** MulticaInstallation stage */
            stage?: (string|null);

            /** MulticaInstallation log */
            log?: (string|null);
        }

        /** Represents a MulticaInstallation. */
        class MulticaInstallation implements IMulticaInstallation {

            /**
             * Constructs a new MulticaInstallation.
             * @param [properties] Properties to set
             */
            constructor(properties?: muster.v1.IMulticaInstallation);

            /** MulticaInstallation busy. */
            public busy: boolean;

            /** MulticaInstallation finished. */
            public finished: boolean;

            /** MulticaInstallation succeeded. */
            public succeeded: boolean;

            /** MulticaInstallation stage. */
            public stage: string;

            /** MulticaInstallation log. */
            public log: string;

            /**
             * Creates a new MulticaInstallation instance using the specified properties.
             * @param [properties] Properties to set
             * @returns MulticaInstallation instance
             */
            public static create(properties?: muster.v1.IMulticaInstallation): muster.v1.MulticaInstallation;

            /**
             * Encodes the specified MulticaInstallation message. Does not implicitly {@link muster.v1.MulticaInstallation.verify|verify} messages.
             * @param message MulticaInstallation message or plain object to encode
             * @param [writer] Writer to encode to
             * @returns Writer
             */
            public static encode(message: muster.v1.IMulticaInstallation, writer?: $protobuf.Writer): $protobuf.Writer;

            /**
             * Decodes a MulticaInstallation message from the specified reader or buffer.
             * @param reader Reader or buffer to decode from
             * @param [length] Message length if known beforehand
             * @returns MulticaInstallation
             * @throws {Error} If the payload is not a reader or valid buffer
             * @throws {$protobuf.util.ProtocolError} If required fields are missing
             */
            public static decode(reader: ($protobuf.Reader|Uint8Array), length?: number): muster.v1.MulticaInstallation;

            /**
             * Gets the default type url for MulticaInstallation
             * @param [typeUrlPrefix] your custom typeUrlPrefix(default "type.googleapis.com")
             * @returns The default type url
             */
            public static getTypeUrl(typeUrlPrefix?: string): string;
        }

        /** Properties of a MulticaBrowseRequest. */
        interface IMulticaBrowseRequest {

            /** MulticaBrowseRequest workspaceId */
            workspaceId?: (string|null);

            /** MulticaBrowseRequest offset */
            offset?: (number|null);

            /** MulticaBrowseRequest issueId */
            issueId?: (string|null);

            /** MulticaBrowseRequest agentId */
            agentId?: (string|null);
        }

        /** Represents a MulticaBrowseRequest. */
        class MulticaBrowseRequest implements IMulticaBrowseRequest {

            /**
             * Constructs a new MulticaBrowseRequest.
             * @param [properties] Properties to set
             */
            constructor(properties?: muster.v1.IMulticaBrowseRequest);

            /** MulticaBrowseRequest workspaceId. */
            public workspaceId: string;

            /** MulticaBrowseRequest offset. */
            public offset: number;

            /** MulticaBrowseRequest issueId. */
            public issueId: string;

            /** MulticaBrowseRequest agentId. */
            public agentId: string;

            /**
             * Creates a new MulticaBrowseRequest instance using the specified properties.
             * @param [properties] Properties to set
             * @returns MulticaBrowseRequest instance
             */
            public static create(properties?: muster.v1.IMulticaBrowseRequest): muster.v1.MulticaBrowseRequest;

            /**
             * Encodes the specified MulticaBrowseRequest message. Does not implicitly {@link muster.v1.MulticaBrowseRequest.verify|verify} messages.
             * @param message MulticaBrowseRequest message or plain object to encode
             * @param [writer] Writer to encode to
             * @returns Writer
             */
            public static encode(message: muster.v1.IMulticaBrowseRequest, writer?: $protobuf.Writer): $protobuf.Writer;

            /**
             * Decodes a MulticaBrowseRequest message from the specified reader or buffer.
             * @param reader Reader or buffer to decode from
             * @param [length] Message length if known beforehand
             * @returns MulticaBrowseRequest
             * @throws {Error} If the payload is not a reader or valid buffer
             * @throws {$protobuf.util.ProtocolError} If required fields are missing
             */
            public static decode(reader: ($protobuf.Reader|Uint8Array), length?: number): muster.v1.MulticaBrowseRequest;

            /**
             * Gets the default type url for MulticaBrowseRequest
             * @param [typeUrlPrefix] your custom typeUrlPrefix(default "type.googleapis.com")
             * @returns The default type url
             */
            public static getTypeUrl(typeUrlPrefix?: string): string;
        }

        /** Properties of a MulticaWorkspace. */
        interface IMulticaWorkspace {

            /** MulticaWorkspace id */
            id?: (string|null);

            /** MulticaWorkspace name */
            name?: (string|null);
        }

        /** Represents a MulticaWorkspace. */
        class MulticaWorkspace implements IMulticaWorkspace {

            /**
             * Constructs a new MulticaWorkspace.
             * @param [properties] Properties to set
             */
            constructor(properties?: muster.v1.IMulticaWorkspace);

            /** MulticaWorkspace id. */
            public id: string;

            /** MulticaWorkspace name. */
            public name: string;

            /**
             * Creates a new MulticaWorkspace instance using the specified properties.
             * @param [properties] Properties to set
             * @returns MulticaWorkspace instance
             */
            public static create(properties?: muster.v1.IMulticaWorkspace): muster.v1.MulticaWorkspace;

            /**
             * Encodes the specified MulticaWorkspace message. Does not implicitly {@link muster.v1.MulticaWorkspace.verify|verify} messages.
             * @param message MulticaWorkspace message or plain object to encode
             * @param [writer] Writer to encode to
             * @returns Writer
             */
            public static encode(message: muster.v1.IMulticaWorkspace, writer?: $protobuf.Writer): $protobuf.Writer;

            /**
             * Decodes a MulticaWorkspace message from the specified reader or buffer.
             * @param reader Reader or buffer to decode from
             * @param [length] Message length if known beforehand
             * @returns MulticaWorkspace
             * @throws {Error} If the payload is not a reader or valid buffer
             * @throws {$protobuf.util.ProtocolError} If required fields are missing
             */
            public static decode(reader: ($protobuf.Reader|Uint8Array), length?: number): muster.v1.MulticaWorkspace;

            /**
             * Gets the default type url for MulticaWorkspace
             * @param [typeUrlPrefix] your custom typeUrlPrefix(default "type.googleapis.com")
             * @returns The default type url
             */
            public static getTypeUrl(typeUrlPrefix?: string): string;
        }

        /** Properties of a MulticaIssue. */
        interface IMulticaIssue {

            /** MulticaIssue id */
            id?: (string|null);

            /** MulticaIssue identifier */
            identifier?: (string|null);

            /** MulticaIssue title */
            title?: (string|null);

            /** MulticaIssue description */
            description?: (string|null);

            /** MulticaIssue status */
            status?: (string|null);

            /** MulticaIssue priority */
            priority?: (string|null);

            /** MulticaIssue assigneeId */
            assigneeId?: (string|null);

            /** MulticaIssue assigneeType */
            assigneeType?: (string|null);

            /** MulticaIssue updatedAt */
            updatedAt?: (string|null);

            /** MulticaIssue revision */
            revision?: (string|null);
        }

        /** Represents a MulticaIssue. */
        class MulticaIssue implements IMulticaIssue {

            /**
             * Constructs a new MulticaIssue.
             * @param [properties] Properties to set
             */
            constructor(properties?: muster.v1.IMulticaIssue);

            /** MulticaIssue id. */
            public id: string;

            /** MulticaIssue identifier. */
            public identifier: string;

            /** MulticaIssue title. */
            public title: string;

            /** MulticaIssue description. */
            public description: string;

            /** MulticaIssue status. */
            public status: string;

            /** MulticaIssue priority. */
            public priority: string;

            /** MulticaIssue assigneeId. */
            public assigneeId: string;

            /** MulticaIssue assigneeType. */
            public assigneeType: string;

            /** MulticaIssue updatedAt. */
            public updatedAt: string;

            /** MulticaIssue revision. */
            public revision: string;

            /**
             * Creates a new MulticaIssue instance using the specified properties.
             * @param [properties] Properties to set
             * @returns MulticaIssue instance
             */
            public static create(properties?: muster.v1.IMulticaIssue): muster.v1.MulticaIssue;

            /**
             * Encodes the specified MulticaIssue message. Does not implicitly {@link muster.v1.MulticaIssue.verify|verify} messages.
             * @param message MulticaIssue message or plain object to encode
             * @param [writer] Writer to encode to
             * @returns Writer
             */
            public static encode(message: muster.v1.IMulticaIssue, writer?: $protobuf.Writer): $protobuf.Writer;

            /**
             * Decodes a MulticaIssue message from the specified reader or buffer.
             * @param reader Reader or buffer to decode from
             * @param [length] Message length if known beforehand
             * @returns MulticaIssue
             * @throws {Error} If the payload is not a reader or valid buffer
             * @throws {$protobuf.util.ProtocolError} If required fields are missing
             */
            public static decode(reader: ($protobuf.Reader|Uint8Array), length?: number): muster.v1.MulticaIssue;

            /**
             * Gets the default type url for MulticaIssue
             * @param [typeUrlPrefix] your custom typeUrlPrefix(default "type.googleapis.com")
             * @returns The default type url
             */
            public static getTypeUrl(typeUrlPrefix?: string): string;
        }

        /** Properties of a MulticaAgent. */
        interface IMulticaAgent {

            /** MulticaAgent id */
            id?: (string|null);

            /** MulticaAgent name */
            name?: (string|null);

            /** MulticaAgent description */
            description?: (string|null);

            /** MulticaAgent status */
            status?: (string|null);

            /** MulticaAgent runtimeId */
            runtimeId?: (string|null);

            /** MulticaAgent model */
            model?: (string|null);

            /** MulticaAgent instructions */
            instructions?: (string|null);

            /** MulticaAgent maxConcurrentTasks */
            maxConcurrentTasks?: (number|null);

            /** MulticaAgent revision */
            revision?: (string|null);

            /** MulticaAgent editable */
            editable?: (boolean|null);
        }

        /** Represents a MulticaAgent. */
        class MulticaAgent implements IMulticaAgent {

            /**
             * Constructs a new MulticaAgent.
             * @param [properties] Properties to set
             */
            constructor(properties?: muster.v1.IMulticaAgent);

            /** MulticaAgent id. */
            public id: string;

            /** MulticaAgent name. */
            public name: string;

            /** MulticaAgent description. */
            public description: string;

            /** MulticaAgent status. */
            public status: string;

            /** MulticaAgent runtimeId. */
            public runtimeId: string;

            /** MulticaAgent model. */
            public model: string;

            /** MulticaAgent instructions. */
            public instructions: string;

            /** MulticaAgent maxConcurrentTasks. */
            public maxConcurrentTasks: number;

            /** MulticaAgent revision. */
            public revision: string;

            /** MulticaAgent editable. */
            public editable: boolean;

            /**
             * Creates a new MulticaAgent instance using the specified properties.
             * @param [properties] Properties to set
             * @returns MulticaAgent instance
             */
            public static create(properties?: muster.v1.IMulticaAgent): muster.v1.MulticaAgent;

            /**
             * Encodes the specified MulticaAgent message. Does not implicitly {@link muster.v1.MulticaAgent.verify|verify} messages.
             * @param message MulticaAgent message or plain object to encode
             * @param [writer] Writer to encode to
             * @returns Writer
             */
            public static encode(message: muster.v1.IMulticaAgent, writer?: $protobuf.Writer): $protobuf.Writer;

            /**
             * Decodes a MulticaAgent message from the specified reader or buffer.
             * @param reader Reader or buffer to decode from
             * @param [length] Message length if known beforehand
             * @returns MulticaAgent
             * @throws {Error} If the payload is not a reader or valid buffer
             * @throws {$protobuf.util.ProtocolError} If required fields are missing
             */
            public static decode(reader: ($protobuf.Reader|Uint8Array), length?: number): muster.v1.MulticaAgent;

            /**
             * Gets the default type url for MulticaAgent
             * @param [typeUrlPrefix] your custom typeUrlPrefix(default "type.googleapis.com")
             * @returns The default type url
             */
            public static getTypeUrl(typeUrlPrefix?: string): string;
        }

        /** Properties of a MulticaRuntime. */
        interface IMulticaRuntime {

            /** MulticaRuntime id */
            id?: (string|null);

            /** MulticaRuntime name */
            name?: (string|null);

            /** MulticaRuntime provider */
            provider?: (string|null);

            /** MulticaRuntime status */
            status?: (string|null);

            /** MulticaRuntime lastSeenAt */
            lastSeenAt?: (string|null);

            /** MulticaRuntime deviceInfo */
            deviceInfo?: (string|null);
        }

        /** Represents a MulticaRuntime. */
        class MulticaRuntime implements IMulticaRuntime {

            /**
             * Constructs a new MulticaRuntime.
             * @param [properties] Properties to set
             */
            constructor(properties?: muster.v1.IMulticaRuntime);

            /** MulticaRuntime id. */
            public id: string;

            /** MulticaRuntime name. */
            public name: string;

            /** MulticaRuntime provider. */
            public provider: string;

            /** MulticaRuntime status. */
            public status: string;

            /** MulticaRuntime lastSeenAt. */
            public lastSeenAt: string;

            /** MulticaRuntime deviceInfo. */
            public deviceInfo: string;

            /**
             * Creates a new MulticaRuntime instance using the specified properties.
             * @param [properties] Properties to set
             * @returns MulticaRuntime instance
             */
            public static create(properties?: muster.v1.IMulticaRuntime): muster.v1.MulticaRuntime;

            /**
             * Encodes the specified MulticaRuntime message. Does not implicitly {@link muster.v1.MulticaRuntime.verify|verify} messages.
             * @param message MulticaRuntime message or plain object to encode
             * @param [writer] Writer to encode to
             * @returns Writer
             */
            public static encode(message: muster.v1.IMulticaRuntime, writer?: $protobuf.Writer): $protobuf.Writer;

            /**
             * Decodes a MulticaRuntime message from the specified reader or buffer.
             * @param reader Reader or buffer to decode from
             * @param [length] Message length if known beforehand
             * @returns MulticaRuntime
             * @throws {Error} If the payload is not a reader or valid buffer
             * @throws {$protobuf.util.ProtocolError} If required fields are missing
             */
            public static decode(reader: ($protobuf.Reader|Uint8Array), length?: number): muster.v1.MulticaRuntime;

            /**
             * Gets the default type url for MulticaRuntime
             * @param [typeUrlPrefix] your custom typeUrlPrefix(default "type.googleapis.com")
             * @returns The default type url
             */
            public static getTypeUrl(typeUrlPrefix?: string): string;
        }

        /** Properties of a MulticaStatusChoice. */
        interface IMulticaStatusChoice {

            /** MulticaStatusChoice key */
            key?: (string|null);

            /** MulticaStatusChoice title */
            title?: (string|null);
        }

        /** Represents a MulticaStatusChoice. */
        class MulticaStatusChoice implements IMulticaStatusChoice {

            /**
             * Constructs a new MulticaStatusChoice.
             * @param [properties] Properties to set
             */
            constructor(properties?: muster.v1.IMulticaStatusChoice);

            /** MulticaStatusChoice key. */
            public key: string;

            /** MulticaStatusChoice title. */
            public title: string;

            /**
             * Creates a new MulticaStatusChoice instance using the specified properties.
             * @param [properties] Properties to set
             * @returns MulticaStatusChoice instance
             */
            public static create(properties?: muster.v1.IMulticaStatusChoice): muster.v1.MulticaStatusChoice;

            /**
             * Encodes the specified MulticaStatusChoice message. Does not implicitly {@link muster.v1.MulticaStatusChoice.verify|verify} messages.
             * @param message MulticaStatusChoice message or plain object to encode
             * @param [writer] Writer to encode to
             * @returns Writer
             */
            public static encode(message: muster.v1.IMulticaStatusChoice, writer?: $protobuf.Writer): $protobuf.Writer;

            /**
             * Decodes a MulticaStatusChoice message from the specified reader or buffer.
             * @param reader Reader or buffer to decode from
             * @param [length] Message length if known beforehand
             * @returns MulticaStatusChoice
             * @throws {Error} If the payload is not a reader or valid buffer
             * @throws {$protobuf.util.ProtocolError} If required fields are missing
             */
            public static decode(reader: ($protobuf.Reader|Uint8Array), length?: number): muster.v1.MulticaStatusChoice;

            /**
             * Gets the default type url for MulticaStatusChoice
             * @param [typeUrlPrefix] your custom typeUrlPrefix(default "type.googleapis.com")
             * @returns The default type url
             */
            public static getTypeUrl(typeUrlPrefix?: string): string;
        }

        /** Properties of a MulticaRun. */
        interface IMulticaRun {

            /** MulticaRun id */
            id?: (string|null);

            /** MulticaRun agentId */
            agentId?: (string|null);

            /** MulticaRun status */
            status?: (string|null);

            /** MulticaRun createdAt */
            createdAt?: (string|null);

            /** MulticaRun completedAt */
            completedAt?: (string|null);

            /** MulticaRun failureReason */
            failureReason?: (string|null);

            /** MulticaRun canCancel */
            canCancel?: (boolean|null);
        }

        /** Represents a MulticaRun. */
        class MulticaRun implements IMulticaRun {

            /**
             * Constructs a new MulticaRun.
             * @param [properties] Properties to set
             */
            constructor(properties?: muster.v1.IMulticaRun);

            /** MulticaRun id. */
            public id: string;

            /** MulticaRun agentId. */
            public agentId: string;

            /** MulticaRun status. */
            public status: string;

            /** MulticaRun createdAt. */
            public createdAt: string;

            /** MulticaRun completedAt. */
            public completedAt: string;

            /** MulticaRun failureReason. */
            public failureReason: string;

            /** MulticaRun canCancel. */
            public canCancel: boolean;

            /**
             * Creates a new MulticaRun instance using the specified properties.
             * @param [properties] Properties to set
             * @returns MulticaRun instance
             */
            public static create(properties?: muster.v1.IMulticaRun): muster.v1.MulticaRun;

            /**
             * Encodes the specified MulticaRun message. Does not implicitly {@link muster.v1.MulticaRun.verify|verify} messages.
             * @param message MulticaRun message or plain object to encode
             * @param [writer] Writer to encode to
             * @returns Writer
             */
            public static encode(message: muster.v1.IMulticaRun, writer?: $protobuf.Writer): $protobuf.Writer;

            /**
             * Decodes a MulticaRun message from the specified reader or buffer.
             * @param reader Reader or buffer to decode from
             * @param [length] Message length if known beforehand
             * @returns MulticaRun
             * @throws {Error} If the payload is not a reader or valid buffer
             * @throws {$protobuf.util.ProtocolError} If required fields are missing
             */
            public static decode(reader: ($protobuf.Reader|Uint8Array), length?: number): muster.v1.MulticaRun;

            /**
             * Gets the default type url for MulticaRun
             * @param [typeUrlPrefix] your custom typeUrlPrefix(default "type.googleapis.com")
             * @returns The default type url
             */
            public static getTypeUrl(typeUrlPrefix?: string): string;
        }

        /** Properties of a MulticaComment. */
        interface IMulticaComment {

            /** MulticaComment id */
            id?: (string|null);

            /** MulticaComment content */
            content?: (string|null);

            /** MulticaComment authorType */
            authorType?: (string|null);

            /** MulticaComment createdAt */
            createdAt?: (string|null);
        }

        /** Represents a MulticaComment. */
        class MulticaComment implements IMulticaComment {

            /**
             * Constructs a new MulticaComment.
             * @param [properties] Properties to set
             */
            constructor(properties?: muster.v1.IMulticaComment);

            /** MulticaComment id. */
            public id: string;

            /** MulticaComment content. */
            public content: string;

            /** MulticaComment authorType. */
            public authorType: string;

            /** MulticaComment createdAt. */
            public createdAt: string;

            /**
             * Creates a new MulticaComment instance using the specified properties.
             * @param [properties] Properties to set
             * @returns MulticaComment instance
             */
            public static create(properties?: muster.v1.IMulticaComment): muster.v1.MulticaComment;

            /**
             * Encodes the specified MulticaComment message. Does not implicitly {@link muster.v1.MulticaComment.verify|verify} messages.
             * @param message MulticaComment message or plain object to encode
             * @param [writer] Writer to encode to
             * @returns Writer
             */
            public static encode(message: muster.v1.IMulticaComment, writer?: $protobuf.Writer): $protobuf.Writer;

            /**
             * Decodes a MulticaComment message from the specified reader or buffer.
             * @param reader Reader or buffer to decode from
             * @param [length] Message length if known beforehand
             * @returns MulticaComment
             * @throws {Error} If the payload is not a reader or valid buffer
             * @throws {$protobuf.util.ProtocolError} If required fields are missing
             */
            public static decode(reader: ($protobuf.Reader|Uint8Array), length?: number): muster.v1.MulticaComment;

            /**
             * Gets the default type url for MulticaComment
             * @param [typeUrlPrefix] your custom typeUrlPrefix(default "type.googleapis.com")
             * @returns The default type url
             */
            public static getTypeUrl(typeUrlPrefix?: string): string;
        }

        /** Properties of a MulticaPage. */
        interface IMulticaPage {

            /** MulticaPage workspaces */
            workspaces?: (muster.v1.IMulticaWorkspace[]|null);

            /** MulticaPage workspaceId */
            workspaceId?: (string|null);

            /** MulticaPage issues */
            issues?: (muster.v1.IMulticaIssue[]|null);

            /** MulticaPage agents */
            agents?: (muster.v1.IMulticaAgent[]|null);

            /** MulticaPage runtimes */
            runtimes?: (muster.v1.IMulticaRuntime[]|null);

            /** MulticaPage offset */
            offset?: (number|null);

            /** MulticaPage hasMore */
            hasMore?: (boolean|null);

            /** MulticaPage issue */
            issue?: (muster.v1.IMulticaIssue|null);

            /** MulticaPage agent */
            agent?: (muster.v1.IMulticaAgent|null);

            /** MulticaPage busy */
            busy?: (boolean|null);

            /** MulticaPage error */
            error?: (string|null);

            /** MulticaPage nextOffset */
            nextOffset?: (number|null);

            /** MulticaPage previousOffset */
            previousOffset?: (number|null);

            /** MulticaPage runs */
            runs?: (muster.v1.IMulticaRun[]|null);

            /** MulticaPage comments */
            comments?: (muster.v1.IMulticaComment[]|null);

            /** MulticaPage statusChoices */
            statusChoices?: (muster.v1.IMulticaStatusChoice[]|null);
        }

        /** Represents a MulticaPage. */
        class MulticaPage implements IMulticaPage {

            /**
             * Constructs a new MulticaPage.
             * @param [properties] Properties to set
             */
            constructor(properties?: muster.v1.IMulticaPage);

            /** MulticaPage workspaces. */
            public workspaces: muster.v1.IMulticaWorkspace[];

            /** MulticaPage workspaceId. */
            public workspaceId: string;

            /** MulticaPage issues. */
            public issues: muster.v1.IMulticaIssue[];

            /** MulticaPage agents. */
            public agents: muster.v1.IMulticaAgent[];

            /** MulticaPage runtimes. */
            public runtimes: muster.v1.IMulticaRuntime[];

            /** MulticaPage offset. */
            public offset: number;

            /** MulticaPage hasMore. */
            public hasMore: boolean;

            /** MulticaPage issue. */
            public issue?: (muster.v1.IMulticaIssue|null);

            /** MulticaPage agent. */
            public agent?: (muster.v1.IMulticaAgent|null);

            /** MulticaPage busy. */
            public busy: boolean;

            /** MulticaPage error. */
            public error: string;

            /** MulticaPage nextOffset. */
            public nextOffset: number;

            /** MulticaPage previousOffset. */
            public previousOffset: number;

            /** MulticaPage runs. */
            public runs: muster.v1.IMulticaRun[];

            /** MulticaPage comments. */
            public comments: muster.v1.IMulticaComment[];

            /** MulticaPage statusChoices. */
            public statusChoices: muster.v1.IMulticaStatusChoice[];

            /**
             * Creates a new MulticaPage instance using the specified properties.
             * @param [properties] Properties to set
             * @returns MulticaPage instance
             */
            public static create(properties?: muster.v1.IMulticaPage): muster.v1.MulticaPage;

            /**
             * Encodes the specified MulticaPage message. Does not implicitly {@link muster.v1.MulticaPage.verify|verify} messages.
             * @param message MulticaPage message or plain object to encode
             * @param [writer] Writer to encode to
             * @returns Writer
             */
            public static encode(message: muster.v1.IMulticaPage, writer?: $protobuf.Writer): $protobuf.Writer;

            /**
             * Decodes a MulticaPage message from the specified reader or buffer.
             * @param reader Reader or buffer to decode from
             * @param [length] Message length if known beforehand
             * @returns MulticaPage
             * @throws {Error} If the payload is not a reader or valid buffer
             * @throws {$protobuf.util.ProtocolError} If required fields are missing
             */
            public static decode(reader: ($protobuf.Reader|Uint8Array), length?: number): muster.v1.MulticaPage;

            /**
             * Gets the default type url for MulticaPage
             * @param [typeUrlPrefix] your custom typeUrlPrefix(default "type.googleapis.com")
             * @returns The default type url
             */
            public static getTypeUrl(typeUrlPrefix?: string): string;
        }

        /** Properties of an AgentNativeCreateRequest. */
        interface IAgentNativeCreateRequest {

            /** AgentNativeCreateRequest opId */
            opId?: (string|null);

            /** AgentNativeCreateRequest provider */
            provider?: (string|null);

            /** AgentNativeCreateRequest directory */
            directory?: (string|null);

            /** AgentNativeCreateRequest prompt */
            prompt?: (string|null);

            /** AgentNativeCreateRequest model */
            model?: (string|null);

            /** AgentNativeCreateRequest effort */
            effort?: (string|null);
        }

        /** Represents an AgentNativeCreateRequest. */
        class AgentNativeCreateRequest implements IAgentNativeCreateRequest {

            /**
             * Constructs a new AgentNativeCreateRequest.
             * @param [properties] Properties to set
             */
            constructor(properties?: muster.v1.IAgentNativeCreateRequest);

            /** AgentNativeCreateRequest opId. */
            public opId: string;

            /** AgentNativeCreateRequest provider. */
            public provider: string;

            /** AgentNativeCreateRequest directory. */
            public directory: string;

            /** AgentNativeCreateRequest prompt. */
            public prompt: string;

            /** AgentNativeCreateRequest model. */
            public model: string;

            /** AgentNativeCreateRequest effort. */
            public effort: string;

            /**
             * Creates a new AgentNativeCreateRequest instance using the specified properties.
             * @param [properties] Properties to set
             * @returns AgentNativeCreateRequest instance
             */
            public static create(properties?: muster.v1.IAgentNativeCreateRequest): muster.v1.AgentNativeCreateRequest;

            /**
             * Encodes the specified AgentNativeCreateRequest message. Does not implicitly {@link muster.v1.AgentNativeCreateRequest.verify|verify} messages.
             * @param message AgentNativeCreateRequest message or plain object to encode
             * @param [writer] Writer to encode to
             * @returns Writer
             */
            public static encode(message: muster.v1.IAgentNativeCreateRequest, writer?: $protobuf.Writer): $protobuf.Writer;

            /**
             * Decodes an AgentNativeCreateRequest message from the specified reader or buffer.
             * @param reader Reader or buffer to decode from
             * @param [length] Message length if known beforehand
             * @returns AgentNativeCreateRequest
             * @throws {Error} If the payload is not a reader or valid buffer
             * @throws {$protobuf.util.ProtocolError} If required fields are missing
             */
            public static decode(reader: ($protobuf.Reader|Uint8Array), length?: number): muster.v1.AgentNativeCreateRequest;

            /**
             * Gets the default type url for AgentNativeCreateRequest
             * @param [typeUrlPrefix] your custom typeUrlPrefix(default "type.googleapis.com")
             * @returns The default type url
             */
            public static getTypeUrl(typeUrlPrefix?: string): string;
        }

        /** Properties of a VisionRequest. */
        interface IVisionRequest {

            /** VisionRequest action */
            action?: (muster.v1.VisionRequest.Action|null);

            /** VisionRequest enabled */
            enabled?: (boolean|null);

            /** VisionRequest apiFormat */
            apiFormat?: (string|null);

            /** VisionRequest baseUrl */
            baseUrl?: (string|null);

            /** VisionRequest model */
            model?: (string|null);

            /** VisionRequest apiKey */
            apiKey?: (string|null);
        }

        /** Represents a VisionRequest. */
        class VisionRequest implements IVisionRequest {

            /**
             * Constructs a new VisionRequest.
             * @param [properties] Properties to set
             */
            constructor(properties?: muster.v1.IVisionRequest);

            /** VisionRequest action. */
            public action: muster.v1.VisionRequest.Action;

            /** VisionRequest enabled. */
            public enabled: boolean;

            /** VisionRequest apiFormat. */
            public apiFormat: string;

            /** VisionRequest baseUrl. */
            public baseUrl: string;

            /** VisionRequest model. */
            public model: string;

            /** VisionRequest apiKey. */
            public apiKey: string;

            /**
             * Creates a new VisionRequest instance using the specified properties.
             * @param [properties] Properties to set
             * @returns VisionRequest instance
             */
            public static create(properties?: muster.v1.IVisionRequest): muster.v1.VisionRequest;

            /**
             * Encodes the specified VisionRequest message. Does not implicitly {@link muster.v1.VisionRequest.verify|verify} messages.
             * @param message VisionRequest message or plain object to encode
             * @param [writer] Writer to encode to
             * @returns Writer
             */
            public static encode(message: muster.v1.IVisionRequest, writer?: $protobuf.Writer): $protobuf.Writer;

            /**
             * Decodes a VisionRequest message from the specified reader or buffer.
             * @param reader Reader or buffer to decode from
             * @param [length] Message length if known beforehand
             * @returns VisionRequest
             * @throws {Error} If the payload is not a reader or valid buffer
             * @throws {$protobuf.util.ProtocolError} If required fields are missing
             */
            public static decode(reader: ($protobuf.Reader|Uint8Array), length?: number): muster.v1.VisionRequest;

            /**
             * Gets the default type url for VisionRequest
             * @param [typeUrlPrefix] your custom typeUrlPrefix(default "type.googleapis.com")
             * @returns The default type url
             */
            public static getTypeUrl(typeUrlPrefix?: string): string;
        }

        namespace VisionRequest {

            /** Action enum. */
            enum Action {
                GET = 0,
                SAVE = 1,
                TEST = 2,
                CLEAR_KEY = 3
            }
        }

        /** Properties of a VisionStatus. */
        interface IVisionStatus {

            /** VisionStatus supported */
            supported?: (boolean|null);

            /** VisionStatus enabled */
            enabled?: (boolean|null);

            /** VisionStatus apiFormat */
            apiFormat?: (string|null);

            /** VisionStatus baseUrl */
            baseUrl?: (string|null);

            /** VisionStatus model */
            model?: (string|null);

            /** VisionStatus keyStored */
            keyStored?: (boolean|null);

            /** VisionStatus screenRecording */
            screenRecording?: (boolean|null);

            /** VisionStatus message */
            message?: (string|null);

            /** VisionStatus busy */
            busy?: (boolean|null);
        }

        /** Represents a VisionStatus. */
        class VisionStatus implements IVisionStatus {

            /**
             * Constructs a new VisionStatus.
             * @param [properties] Properties to set
             */
            constructor(properties?: muster.v1.IVisionStatus);

            /** VisionStatus supported. */
            public supported: boolean;

            /** VisionStatus enabled. */
            public enabled: boolean;

            /** VisionStatus apiFormat. */
            public apiFormat: string;

            /** VisionStatus baseUrl. */
            public baseUrl: string;

            /** VisionStatus model. */
            public model: string;

            /** VisionStatus keyStored. */
            public keyStored: boolean;

            /** VisionStatus screenRecording. */
            public screenRecording: boolean;

            /** VisionStatus message. */
            public message: string;

            /** VisionStatus busy. */
            public busy: boolean;

            /**
             * Creates a new VisionStatus instance using the specified properties.
             * @param [properties] Properties to set
             * @returns VisionStatus instance
             */
            public static create(properties?: muster.v1.IVisionStatus): muster.v1.VisionStatus;

            /**
             * Encodes the specified VisionStatus message. Does not implicitly {@link muster.v1.VisionStatus.verify|verify} messages.
             * @param message VisionStatus message or plain object to encode
             * @param [writer] Writer to encode to
             * @returns Writer
             */
            public static encode(message: muster.v1.IVisionStatus, writer?: $protobuf.Writer): $protobuf.Writer;

            /**
             * Decodes a VisionStatus message from the specified reader or buffer.
             * @param reader Reader or buffer to decode from
             * @param [length] Message length if known beforehand
             * @returns VisionStatus
             * @throws {Error} If the payload is not a reader or valid buffer
             * @throws {$protobuf.util.ProtocolError} If required fields are missing
             */
            public static decode(reader: ($protobuf.Reader|Uint8Array), length?: number): muster.v1.VisionStatus;

            /**
             * Gets the default type url for VisionStatus
             * @param [typeUrlPrefix] your custom typeUrlPrefix(default "type.googleapis.com")
             * @returns The default type url
             */
            public static getTypeUrl(typeUrlPrefix?: string): string;
        }

        /** Properties of a VoiceInputRequest. */
        interface IVoiceInputRequest {

            /** VoiceInputRequest action */
            action?: (muster.v1.VoiceInputRequest.Action|null);

            /** VoiceInputRequest enabled */
            enabled?: (boolean|null);

            /** VoiceInputRequest apiFormat */
            apiFormat?: (string|null);

            /** VoiceInputRequest baseUrl */
            baseUrl?: (string|null);

            /** VoiceInputRequest model */
            model?: (string|null);

            /** VoiceInputRequest language */
            language?: (string|null);

            /** VoiceInputRequest apiKey */
            apiKey?: (string|null);
        }

        /** Represents a VoiceInputRequest. */
        class VoiceInputRequest implements IVoiceInputRequest {

            /**
             * Constructs a new VoiceInputRequest.
             * @param [properties] Properties to set
             */
            constructor(properties?: muster.v1.IVoiceInputRequest);

            /** VoiceInputRequest action. */
            public action: muster.v1.VoiceInputRequest.Action;

            /** VoiceInputRequest enabled. */
            public enabled: boolean;

            /** VoiceInputRequest apiFormat. */
            public apiFormat: string;

            /** VoiceInputRequest baseUrl. */
            public baseUrl: string;

            /** VoiceInputRequest model. */
            public model: string;

            /** VoiceInputRequest language. */
            public language: string;

            /** VoiceInputRequest apiKey. */
            public apiKey: string;

            /**
             * Creates a new VoiceInputRequest instance using the specified properties.
             * @param [properties] Properties to set
             * @returns VoiceInputRequest instance
             */
            public static create(properties?: muster.v1.IVoiceInputRequest): muster.v1.VoiceInputRequest;

            /**
             * Encodes the specified VoiceInputRequest message. Does not implicitly {@link muster.v1.VoiceInputRequest.verify|verify} messages.
             * @param message VoiceInputRequest message or plain object to encode
             * @param [writer] Writer to encode to
             * @returns Writer
             */
            public static encode(message: muster.v1.IVoiceInputRequest, writer?: $protobuf.Writer): $protobuf.Writer;

            /**
             * Decodes a VoiceInputRequest message from the specified reader or buffer.
             * @param reader Reader or buffer to decode from
             * @param [length] Message length if known beforehand
             * @returns VoiceInputRequest
             * @throws {Error} If the payload is not a reader or valid buffer
             * @throws {$protobuf.util.ProtocolError} If required fields are missing
             */
            public static decode(reader: ($protobuf.Reader|Uint8Array), length?: number): muster.v1.VoiceInputRequest;

            /**
             * Gets the default type url for VoiceInputRequest
             * @param [typeUrlPrefix] your custom typeUrlPrefix(default "type.googleapis.com")
             * @returns The default type url
             */
            public static getTypeUrl(typeUrlPrefix?: string): string;
        }

        namespace VoiceInputRequest {

            /** Action enum. */
            enum Action {
                GET = 0,
                SAVE = 1,
                TEST = 2,
                CLEAR_KEY = 3
            }
        }

        /** Properties of a VoiceInputPreset. */
        interface IVoiceInputPreset {

            /** VoiceInputPreset id */
            id?: (string|null);

            /** VoiceInputPreset label */
            label?: (string|null);

            /** VoiceInputPreset apiFormat */
            apiFormat?: (string|null);

            /** VoiceInputPreset baseUrl */
            baseUrl?: (string|null);

            /** VoiceInputPreset model */
            model?: (string|null);

            /** VoiceInputPreset hint */
            hint?: (string|null);
        }

        /** Represents a VoiceInputPreset. */
        class VoiceInputPreset implements IVoiceInputPreset {

            /**
             * Constructs a new VoiceInputPreset.
             * @param [properties] Properties to set
             */
            constructor(properties?: muster.v1.IVoiceInputPreset);

            /** VoiceInputPreset id. */
            public id: string;

            /** VoiceInputPreset label. */
            public label: string;

            /** VoiceInputPreset apiFormat. */
            public apiFormat: string;

            /** VoiceInputPreset baseUrl. */
            public baseUrl: string;

            /** VoiceInputPreset model. */
            public model: string;

            /** VoiceInputPreset hint. */
            public hint: string;

            /**
             * Creates a new VoiceInputPreset instance using the specified properties.
             * @param [properties] Properties to set
             * @returns VoiceInputPreset instance
             */
            public static create(properties?: muster.v1.IVoiceInputPreset): muster.v1.VoiceInputPreset;

            /**
             * Encodes the specified VoiceInputPreset message. Does not implicitly {@link muster.v1.VoiceInputPreset.verify|verify} messages.
             * @param message VoiceInputPreset message or plain object to encode
             * @param [writer] Writer to encode to
             * @returns Writer
             */
            public static encode(message: muster.v1.IVoiceInputPreset, writer?: $protobuf.Writer): $protobuf.Writer;

            /**
             * Decodes a VoiceInputPreset message from the specified reader or buffer.
             * @param reader Reader or buffer to decode from
             * @param [length] Message length if known beforehand
             * @returns VoiceInputPreset
             * @throws {Error} If the payload is not a reader or valid buffer
             * @throws {$protobuf.util.ProtocolError} If required fields are missing
             */
            public static decode(reader: ($protobuf.Reader|Uint8Array), length?: number): muster.v1.VoiceInputPreset;

            /**
             * Gets the default type url for VoiceInputPreset
             * @param [typeUrlPrefix] your custom typeUrlPrefix(default "type.googleapis.com")
             * @returns The default type url
             */
            public static getTypeUrl(typeUrlPrefix?: string): string;
        }

        /** Properties of a VoiceInputStatus. */
        interface IVoiceInputStatus {

            /** VoiceInputStatus supported */
            supported?: (boolean|null);

            /** VoiceInputStatus enabled */
            enabled?: (boolean|null);

            /** VoiceInputStatus apiFormat */
            apiFormat?: (string|null);

            /** VoiceInputStatus baseUrl */
            baseUrl?: (string|null);

            /** VoiceInputStatus model */
            model?: (string|null);

            /** VoiceInputStatus language */
            language?: (string|null);

            /** VoiceInputStatus keyStored */
            keyStored?: (boolean|null);

            /** VoiceInputStatus message */
            message?: (string|null);

            /** VoiceInputStatus busy */
            busy?: (boolean|null);

            /** VoiceInputStatus presets */
            presets?: (muster.v1.IVoiceInputPreset[]|null);
        }

        /** Represents a VoiceInputStatus. */
        class VoiceInputStatus implements IVoiceInputStatus {

            /**
             * Constructs a new VoiceInputStatus.
             * @param [properties] Properties to set
             */
            constructor(properties?: muster.v1.IVoiceInputStatus);

            /** VoiceInputStatus supported. */
            public supported: boolean;

            /** VoiceInputStatus enabled. */
            public enabled: boolean;

            /** VoiceInputStatus apiFormat. */
            public apiFormat: string;

            /** VoiceInputStatus baseUrl. */
            public baseUrl: string;

            /** VoiceInputStatus model. */
            public model: string;

            /** VoiceInputStatus language. */
            public language: string;

            /** VoiceInputStatus keyStored. */
            public keyStored: boolean;

            /** VoiceInputStatus message. */
            public message: string;

            /** VoiceInputStatus busy. */
            public busy: boolean;

            /** VoiceInputStatus presets. */
            public presets: muster.v1.IVoiceInputPreset[];

            /**
             * Creates a new VoiceInputStatus instance using the specified properties.
             * @param [properties] Properties to set
             * @returns VoiceInputStatus instance
             */
            public static create(properties?: muster.v1.IVoiceInputStatus): muster.v1.VoiceInputStatus;

            /**
             * Encodes the specified VoiceInputStatus message. Does not implicitly {@link muster.v1.VoiceInputStatus.verify|verify} messages.
             * @param message VoiceInputStatus message or plain object to encode
             * @param [writer] Writer to encode to
             * @returns Writer
             */
            public static encode(message: muster.v1.IVoiceInputStatus, writer?: $protobuf.Writer): $protobuf.Writer;

            /**
             * Decodes a VoiceInputStatus message from the specified reader or buffer.
             * @param reader Reader or buffer to decode from
             * @param [length] Message length if known beforehand
             * @returns VoiceInputStatus
             * @throws {Error} If the payload is not a reader or valid buffer
             * @throws {$protobuf.util.ProtocolError} If required fields are missing
             */
            public static decode(reader: ($protobuf.Reader|Uint8Array), length?: number): muster.v1.VoiceInputStatus;

            /**
             * Gets the default type url for VoiceInputStatus
             * @param [typeUrlPrefix] your custom typeUrlPrefix(default "type.googleapis.com")
             * @returns The default type url
             */
            public static getTypeUrl(typeUrlPrefix?: string): string;
        }

        /** Properties of a TranscribeRequest. */
        interface ITranscribeRequest {

            /** TranscribeRequest audio */
            audio?: (Uint8Array|null);

            /** TranscribeRequest mediaType */
            mediaType?: (string|null);
        }

        /** Represents a TranscribeRequest. */
        class TranscribeRequest implements ITranscribeRequest {

            /**
             * Constructs a new TranscribeRequest.
             * @param [properties] Properties to set
             */
            constructor(properties?: muster.v1.ITranscribeRequest);

            /** TranscribeRequest audio. */
            public audio: Uint8Array;

            /** TranscribeRequest mediaType. */
            public mediaType: string;

            /**
             * Creates a new TranscribeRequest instance using the specified properties.
             * @param [properties] Properties to set
             * @returns TranscribeRequest instance
             */
            public static create(properties?: muster.v1.ITranscribeRequest): muster.v1.TranscribeRequest;

            /**
             * Encodes the specified TranscribeRequest message. Does not implicitly {@link muster.v1.TranscribeRequest.verify|verify} messages.
             * @param message TranscribeRequest message or plain object to encode
             * @param [writer] Writer to encode to
             * @returns Writer
             */
            public static encode(message: muster.v1.ITranscribeRequest, writer?: $protobuf.Writer): $protobuf.Writer;

            /**
             * Decodes a TranscribeRequest message from the specified reader or buffer.
             * @param reader Reader or buffer to decode from
             * @param [length] Message length if known beforehand
             * @returns TranscribeRequest
             * @throws {Error} If the payload is not a reader or valid buffer
             * @throws {$protobuf.util.ProtocolError} If required fields are missing
             */
            public static decode(reader: ($protobuf.Reader|Uint8Array), length?: number): muster.v1.TranscribeRequest;

            /**
             * Gets the default type url for TranscribeRequest
             * @param [typeUrlPrefix] your custom typeUrlPrefix(default "type.googleapis.com")
             * @returns The default type url
             */
            public static getTypeUrl(typeUrlPrefix?: string): string;
        }

        /** Properties of a Transcript. */
        interface ITranscript {

            /** Transcript text */
            text?: (string|null);
        }

        /** Represents a Transcript. */
        class Transcript implements ITranscript {

            /**
             * Constructs a new Transcript.
             * @param [properties] Properties to set
             */
            constructor(properties?: muster.v1.ITranscript);

            /** Transcript text. */
            public text: string;

            /**
             * Creates a new Transcript instance using the specified properties.
             * @param [properties] Properties to set
             * @returns Transcript instance
             */
            public static create(properties?: muster.v1.ITranscript): muster.v1.Transcript;

            /**
             * Encodes the specified Transcript message. Does not implicitly {@link muster.v1.Transcript.verify|verify} messages.
             * @param message Transcript message or plain object to encode
             * @param [writer] Writer to encode to
             * @returns Writer
             */
            public static encode(message: muster.v1.ITranscript, writer?: $protobuf.Writer): $protobuf.Writer;

            /**
             * Decodes a Transcript message from the specified reader or buffer.
             * @param reader Reader or buffer to decode from
             * @param [length] Message length if known beforehand
             * @returns Transcript
             * @throws {Error} If the payload is not a reader or valid buffer
             * @throws {$protobuf.util.ProtocolError} If required fields are missing
             */
            public static decode(reader: ($protobuf.Reader|Uint8Array), length?: number): muster.v1.Transcript;

            /**
             * Gets the default type url for Transcript
             * @param [typeUrlPrefix] your custom typeUrlPrefix(default "type.googleapis.com")
             * @returns The default type url
             */
            public static getTypeUrl(typeUrlPrefix?: string): string;
        }

        /** Properties of an AgentSchedulerRequest. */
        interface IAgentSchedulerRequest {

            /** AgentSchedulerRequest grant */
            grant?: (muster.v1.IAgentSchedulerGrant|null);

            /** AgentSchedulerRequest revoke */
            revoke?: (muster.v1.IAgentSchedulerTask|null);

            /** AgentSchedulerRequest status */
            status?: (muster.v1.IAgentSchedulerTask|null);

            /** AgentSchedulerRequest operate */
            operate?: (muster.v1.IAgentSchedulerOperate|null);

            /** AgentSchedulerRequest reconcile */
            reconcile?: (muster.v1.IAgentSchedulerOperate|null);

            /** AgentSchedulerRequest adopt */
            adopt?: (muster.v1.IAgentSchedulerAdopt|null);
        }

        /** Represents an AgentSchedulerRequest. */
        class AgentSchedulerRequest implements IAgentSchedulerRequest {

            /**
             * Constructs a new AgentSchedulerRequest.
             * @param [properties] Properties to set
             */
            constructor(properties?: muster.v1.IAgentSchedulerRequest);

            /** AgentSchedulerRequest grant. */
            public grant?: (muster.v1.IAgentSchedulerGrant|null);

            /** AgentSchedulerRequest revoke. */
            public revoke?: (muster.v1.IAgentSchedulerTask|null);

            /** AgentSchedulerRequest status. */
            public status?: (muster.v1.IAgentSchedulerTask|null);

            /** AgentSchedulerRequest operate. */
            public operate?: (muster.v1.IAgentSchedulerOperate|null);

            /** AgentSchedulerRequest reconcile. */
            public reconcile?: (muster.v1.IAgentSchedulerOperate|null);

            /** AgentSchedulerRequest adopt. */
            public adopt?: (muster.v1.IAgentSchedulerAdopt|null);

            /** AgentSchedulerRequest action. */
            public action?: ("grant"|"revoke"|"status"|"operate"|"reconcile"|"adopt");

            /**
             * Creates a new AgentSchedulerRequest instance using the specified properties.
             * @param [properties] Properties to set
             * @returns AgentSchedulerRequest instance
             */
            public static create(properties?: muster.v1.IAgentSchedulerRequest): muster.v1.AgentSchedulerRequest;

            /**
             * Encodes the specified AgentSchedulerRequest message. Does not implicitly {@link muster.v1.AgentSchedulerRequest.verify|verify} messages.
             * @param message AgentSchedulerRequest message or plain object to encode
             * @param [writer] Writer to encode to
             * @returns Writer
             */
            public static encode(message: muster.v1.IAgentSchedulerRequest, writer?: $protobuf.Writer): $protobuf.Writer;

            /**
             * Decodes an AgentSchedulerRequest message from the specified reader or buffer.
             * @param reader Reader or buffer to decode from
             * @param [length] Message length if known beforehand
             * @returns AgentSchedulerRequest
             * @throws {Error} If the payload is not a reader or valid buffer
             * @throws {$protobuf.util.ProtocolError} If required fields are missing
             */
            public static decode(reader: ($protobuf.Reader|Uint8Array), length?: number): muster.v1.AgentSchedulerRequest;

            /**
             * Gets the default type url for AgentSchedulerRequest
             * @param [typeUrlPrefix] your custom typeUrlPrefix(default "type.googleapis.com")
             * @returns The default type url
             */
            public static getTypeUrl(typeUrlPrefix?: string): string;
        }

        /** Properties of an AgentSchedulerGrant. */
        interface IAgentSchedulerGrant {

            /** AgentSchedulerGrant taskId */
            taskId?: (string|null);

            /** AgentSchedulerGrant contractSha256 */
            contractSha256?: (string|null);

            /** AgentSchedulerGrant provider */
            provider?: (string|null);

            /** AgentSchedulerGrant directory */
            directory?: (string|null);

            /** AgentSchedulerGrant model */
            model?: (string|null);

            /** AgentSchedulerGrant effort */
            effort?: (string|null);

            /** AgentSchedulerGrant ttlSeconds */
            ttlSeconds?: (number|Long|null);
        }

        /** Represents an AgentSchedulerGrant. */
        class AgentSchedulerGrant implements IAgentSchedulerGrant {

            /**
             * Constructs a new AgentSchedulerGrant.
             * @param [properties] Properties to set
             */
            constructor(properties?: muster.v1.IAgentSchedulerGrant);

            /** AgentSchedulerGrant taskId. */
            public taskId: string;

            /** AgentSchedulerGrant contractSha256. */
            public contractSha256: string;

            /** AgentSchedulerGrant provider. */
            public provider: string;

            /** AgentSchedulerGrant directory. */
            public directory: string;

            /** AgentSchedulerGrant model. */
            public model: string;

            /** AgentSchedulerGrant effort. */
            public effort: string;

            /** AgentSchedulerGrant ttlSeconds. */
            public ttlSeconds: (number|Long);

            /**
             * Creates a new AgentSchedulerGrant instance using the specified properties.
             * @param [properties] Properties to set
             * @returns AgentSchedulerGrant instance
             */
            public static create(properties?: muster.v1.IAgentSchedulerGrant): muster.v1.AgentSchedulerGrant;

            /**
             * Encodes the specified AgentSchedulerGrant message. Does not implicitly {@link muster.v1.AgentSchedulerGrant.verify|verify} messages.
             * @param message AgentSchedulerGrant message or plain object to encode
             * @param [writer] Writer to encode to
             * @returns Writer
             */
            public static encode(message: muster.v1.IAgentSchedulerGrant, writer?: $protobuf.Writer): $protobuf.Writer;

            /**
             * Decodes an AgentSchedulerGrant message from the specified reader or buffer.
             * @param reader Reader or buffer to decode from
             * @param [length] Message length if known beforehand
             * @returns AgentSchedulerGrant
             * @throws {Error} If the payload is not a reader or valid buffer
             * @throws {$protobuf.util.ProtocolError} If required fields are missing
             */
            public static decode(reader: ($protobuf.Reader|Uint8Array), length?: number): muster.v1.AgentSchedulerGrant;

            /**
             * Gets the default type url for AgentSchedulerGrant
             * @param [typeUrlPrefix] your custom typeUrlPrefix(default "type.googleapis.com")
             * @returns The default type url
             */
            public static getTypeUrl(typeUrlPrefix?: string): string;
        }

        /** Properties of an AgentSchedulerTask. */
        interface IAgentSchedulerTask {

            /** AgentSchedulerTask taskId */
            taskId?: (string|null);
        }

        /** Represents an AgentSchedulerTask. */
        class AgentSchedulerTask implements IAgentSchedulerTask {

            /**
             * Constructs a new AgentSchedulerTask.
             * @param [properties] Properties to set
             */
            constructor(properties?: muster.v1.IAgentSchedulerTask);

            /** AgentSchedulerTask taskId. */
            public taskId: string;

            /**
             * Creates a new AgentSchedulerTask instance using the specified properties.
             * @param [properties] Properties to set
             * @returns AgentSchedulerTask instance
             */
            public static create(properties?: muster.v1.IAgentSchedulerTask): muster.v1.AgentSchedulerTask;

            /**
             * Encodes the specified AgentSchedulerTask message. Does not implicitly {@link muster.v1.AgentSchedulerTask.verify|verify} messages.
             * @param message AgentSchedulerTask message or plain object to encode
             * @param [writer] Writer to encode to
             * @returns Writer
             */
            public static encode(message: muster.v1.IAgentSchedulerTask, writer?: $protobuf.Writer): $protobuf.Writer;

            /**
             * Decodes an AgentSchedulerTask message from the specified reader or buffer.
             * @param reader Reader or buffer to decode from
             * @param [length] Message length if known beforehand
             * @returns AgentSchedulerTask
             * @throws {Error} If the payload is not a reader or valid buffer
             * @throws {$protobuf.util.ProtocolError} If required fields are missing
             */
            public static decode(reader: ($protobuf.Reader|Uint8Array), length?: number): muster.v1.AgentSchedulerTask;

            /**
             * Gets the default type url for AgentSchedulerTask
             * @param [typeUrlPrefix] your custom typeUrlPrefix(default "type.googleapis.com")
             * @returns The default type url
             */
            public static getTypeUrl(typeUrlPrefix?: string): string;
        }

        /** Properties of an AgentSchedulerAdopt. */
        interface IAgentSchedulerAdopt {

            /** AgentSchedulerAdopt taskId */
            taskId?: (string|null);

            /** AgentSchedulerAdopt role */
            role?: (string|null);

            /** AgentSchedulerAdopt provider */
            provider?: (string|null);

            /** AgentSchedulerAdopt directory */
            directory?: (string|null);

            /** AgentSchedulerAdopt session */
            session?: (string|null);
        }

        /** Represents an AgentSchedulerAdopt. */
        class AgentSchedulerAdopt implements IAgentSchedulerAdopt {

            /**
             * Constructs a new AgentSchedulerAdopt.
             * @param [properties] Properties to set
             */
            constructor(properties?: muster.v1.IAgentSchedulerAdopt);

            /** AgentSchedulerAdopt taskId. */
            public taskId: string;

            /** AgentSchedulerAdopt role. */
            public role: string;

            /** AgentSchedulerAdopt provider. */
            public provider: string;

            /** AgentSchedulerAdopt directory. */
            public directory: string;

            /** AgentSchedulerAdopt session. */
            public session: string;

            /**
             * Creates a new AgentSchedulerAdopt instance using the specified properties.
             * @param [properties] Properties to set
             * @returns AgentSchedulerAdopt instance
             */
            public static create(properties?: muster.v1.IAgentSchedulerAdopt): muster.v1.AgentSchedulerAdopt;

            /**
             * Encodes the specified AgentSchedulerAdopt message. Does not implicitly {@link muster.v1.AgentSchedulerAdopt.verify|verify} messages.
             * @param message AgentSchedulerAdopt message or plain object to encode
             * @param [writer] Writer to encode to
             * @returns Writer
             */
            public static encode(message: muster.v1.IAgentSchedulerAdopt, writer?: $protobuf.Writer): $protobuf.Writer;

            /**
             * Decodes an AgentSchedulerAdopt message from the specified reader or buffer.
             * @param reader Reader or buffer to decode from
             * @param [length] Message length if known beforehand
             * @returns AgentSchedulerAdopt
             * @throws {Error} If the payload is not a reader or valid buffer
             * @throws {$protobuf.util.ProtocolError} If required fields are missing
             */
            public static decode(reader: ($protobuf.Reader|Uint8Array), length?: number): muster.v1.AgentSchedulerAdopt;

            /**
             * Gets the default type url for AgentSchedulerAdopt
             * @param [typeUrlPrefix] your custom typeUrlPrefix(default "type.googleapis.com")
             * @returns The default type url
             */
            public static getTypeUrl(typeUrlPrefix?: string): string;
        }

        /** Properties of an AgentSchedulerOperate. */
        interface IAgentSchedulerOperate {

            /** AgentSchedulerOperate taskId */
            taskId?: (string|null);

            /** AgentSchedulerOperate opId */
            opId?: (string|null);

            /** AgentSchedulerOperate role */
            role?: (string|null);

            /** AgentSchedulerOperate kind */
            kind?: (string|null);

            /** AgentSchedulerOperate provider */
            provider?: (string|null);

            /** AgentSchedulerOperate directory */
            directory?: (string|null);

            /** AgentSchedulerOperate session */
            session?: (string|null);

            /** AgentSchedulerOperate text */
            text?: (string|null);

            /** AgentSchedulerOperate model */
            model?: (string|null);

            /** AgentSchedulerOperate effort */
            effort?: (string|null);
        }

        /** Represents an AgentSchedulerOperate. */
        class AgentSchedulerOperate implements IAgentSchedulerOperate {

            /**
             * Constructs a new AgentSchedulerOperate.
             * @param [properties] Properties to set
             */
            constructor(properties?: muster.v1.IAgentSchedulerOperate);

            /** AgentSchedulerOperate taskId. */
            public taskId: string;

            /** AgentSchedulerOperate opId. */
            public opId: string;

            /** AgentSchedulerOperate role. */
            public role: string;

            /** AgentSchedulerOperate kind. */
            public kind: string;

            /** AgentSchedulerOperate provider. */
            public provider: string;

            /** AgentSchedulerOperate directory. */
            public directory: string;

            /** AgentSchedulerOperate session. */
            public session: string;

            /** AgentSchedulerOperate text. */
            public text: string;

            /** AgentSchedulerOperate model. */
            public model: string;

            /** AgentSchedulerOperate effort. */
            public effort: string;

            /**
             * Creates a new AgentSchedulerOperate instance using the specified properties.
             * @param [properties] Properties to set
             * @returns AgentSchedulerOperate instance
             */
            public static create(properties?: muster.v1.IAgentSchedulerOperate): muster.v1.AgentSchedulerOperate;

            /**
             * Encodes the specified AgentSchedulerOperate message. Does not implicitly {@link muster.v1.AgentSchedulerOperate.verify|verify} messages.
             * @param message AgentSchedulerOperate message or plain object to encode
             * @param [writer] Writer to encode to
             * @returns Writer
             */
            public static encode(message: muster.v1.IAgentSchedulerOperate, writer?: $protobuf.Writer): $protobuf.Writer;

            /**
             * Decodes an AgentSchedulerOperate message from the specified reader or buffer.
             * @param reader Reader or buffer to decode from
             * @param [length] Message length if known beforehand
             * @returns AgentSchedulerOperate
             * @throws {Error} If the payload is not a reader or valid buffer
             * @throws {$protobuf.util.ProtocolError} If required fields are missing
             */
            public static decode(reader: ($protobuf.Reader|Uint8Array), length?: number): muster.v1.AgentSchedulerOperate;

            /**
             * Gets the default type url for AgentSchedulerOperate
             * @param [typeUrlPrefix] your custom typeUrlPrefix(default "type.googleapis.com")
             * @returns The default type url
             */
            public static getTypeUrl(typeUrlPrefix?: string): string;
        }

        /** Properties of an AgentSchedulerOp. */
        interface IAgentSchedulerOp {

            /** AgentSchedulerOp opId */
            opId?: (string|null);

            /** AgentSchedulerOp kind */
            kind?: (string|null);

            /** AgentSchedulerOp role */
            role?: (string|null);

            /** AgentSchedulerOp session */
            session?: (string|null);

            /** AgentSchedulerOp state */
            state?: (string|null);

            /** AgentSchedulerOp result */
            result?: (string|null);

            /** AgentSchedulerOp message */
            message?: (string|null);

            /** AgentSchedulerOp reservedUnixMs */
            reservedUnixMs?: (number|Long|null);
        }

        /** Represents an AgentSchedulerOp. */
        class AgentSchedulerOp implements IAgentSchedulerOp {

            /**
             * Constructs a new AgentSchedulerOp.
             * @param [properties] Properties to set
             */
            constructor(properties?: muster.v1.IAgentSchedulerOp);

            /** AgentSchedulerOp opId. */
            public opId: string;

            /** AgentSchedulerOp kind. */
            public kind: string;

            /** AgentSchedulerOp role. */
            public role: string;

            /** AgentSchedulerOp session. */
            public session: string;

            /** AgentSchedulerOp state. */
            public state: string;

            /** AgentSchedulerOp result. */
            public result: string;

            /** AgentSchedulerOp message. */
            public message: string;

            /** AgentSchedulerOp reservedUnixMs. */
            public reservedUnixMs: (number|Long);

            /**
             * Creates a new AgentSchedulerOp instance using the specified properties.
             * @param [properties] Properties to set
             * @returns AgentSchedulerOp instance
             */
            public static create(properties?: muster.v1.IAgentSchedulerOp): muster.v1.AgentSchedulerOp;

            /**
             * Encodes the specified AgentSchedulerOp message. Does not implicitly {@link muster.v1.AgentSchedulerOp.verify|verify} messages.
             * @param message AgentSchedulerOp message or plain object to encode
             * @param [writer] Writer to encode to
             * @returns Writer
             */
            public static encode(message: muster.v1.IAgentSchedulerOp, writer?: $protobuf.Writer): $protobuf.Writer;

            /**
             * Decodes an AgentSchedulerOp message from the specified reader or buffer.
             * @param reader Reader or buffer to decode from
             * @param [length] Message length if known beforehand
             * @returns AgentSchedulerOp
             * @throws {Error} If the payload is not a reader or valid buffer
             * @throws {$protobuf.util.ProtocolError} If required fields are missing
             */
            public static decode(reader: ($protobuf.Reader|Uint8Array), length?: number): muster.v1.AgentSchedulerOp;

            /**
             * Gets the default type url for AgentSchedulerOp
             * @param [typeUrlPrefix] your custom typeUrlPrefix(default "type.googleapis.com")
             * @returns The default type url
             */
            public static getTypeUrl(typeUrlPrefix?: string): string;
        }

        /** Properties of an AgentSchedulerStatus. */
        interface IAgentSchedulerStatus {

            /** AgentSchedulerStatus taskId */
            taskId?: (string|null);

            /** AgentSchedulerStatus contractSha256 */
            contractSha256?: (string|null);

            /** AgentSchedulerStatus provider */
            provider?: (string|null);

            /** AgentSchedulerStatus directory */
            directory?: (string|null);

            /** AgentSchedulerStatus model */
            model?: (string|null);

            /** AgentSchedulerStatus effort */
            effort?: (string|null);

            /** AgentSchedulerStatus issuedUnixMs */
            issuedUnixMs?: (number|Long|null);

            /** AgentSchedulerStatus expiresUnixMs */
            expiresUnixMs?: (number|Long|null);

            /** AgentSchedulerStatus revokedUnixMs */
            revokedUnixMs?: (number|Long|null);

            /** AgentSchedulerStatus live */
            live?: (boolean|null);

            /** AgentSchedulerStatus producerSession */
            producerSession?: (string|null);

            /** AgentSchedulerStatus reviewerSession */
            reviewerSession?: (string|null);

            /** AgentSchedulerStatus creates */
            creates?: (number|null);

            /** AgentSchedulerStatus packages */
            packages?: (number|null);

            /** AgentSchedulerStatus reviews */
            reviews?: (number|null);

            /** AgentSchedulerStatus controls */
            controls?: (number|null);

            /** AgentSchedulerStatus ops */
            ops?: (muster.v1.IAgentSchedulerOp[]|null);

            /** AgentSchedulerStatus op */
            op?: (muster.v1.IAgentSchedulerOp|null);

            /** AgentSchedulerStatus adopted */
            adopted?: (string[]|null);
        }

        /** Represents an AgentSchedulerStatus. */
        class AgentSchedulerStatus implements IAgentSchedulerStatus {

            /**
             * Constructs a new AgentSchedulerStatus.
             * @param [properties] Properties to set
             */
            constructor(properties?: muster.v1.IAgentSchedulerStatus);

            /** AgentSchedulerStatus taskId. */
            public taskId: string;

            /** AgentSchedulerStatus contractSha256. */
            public contractSha256: string;

            /** AgentSchedulerStatus provider. */
            public provider: string;

            /** AgentSchedulerStatus directory. */
            public directory: string;

            /** AgentSchedulerStatus model. */
            public model: string;

            /** AgentSchedulerStatus effort. */
            public effort: string;

            /** AgentSchedulerStatus issuedUnixMs. */
            public issuedUnixMs: (number|Long);

            /** AgentSchedulerStatus expiresUnixMs. */
            public expiresUnixMs: (number|Long);

            /** AgentSchedulerStatus revokedUnixMs. */
            public revokedUnixMs: (number|Long);

            /** AgentSchedulerStatus live. */
            public live: boolean;

            /** AgentSchedulerStatus producerSession. */
            public producerSession: string;

            /** AgentSchedulerStatus reviewerSession. */
            public reviewerSession: string;

            /** AgentSchedulerStatus creates. */
            public creates: number;

            /** AgentSchedulerStatus packages. */
            public packages: number;

            /** AgentSchedulerStatus reviews. */
            public reviews: number;

            /** AgentSchedulerStatus controls. */
            public controls: number;

            /** AgentSchedulerStatus ops. */
            public ops: muster.v1.IAgentSchedulerOp[];

            /** AgentSchedulerStatus op. */
            public op?: (muster.v1.IAgentSchedulerOp|null);

            /** AgentSchedulerStatus adopted. */
            public adopted: string[];

            /**
             * Creates a new AgentSchedulerStatus instance using the specified properties.
             * @param [properties] Properties to set
             * @returns AgentSchedulerStatus instance
             */
            public static create(properties?: muster.v1.IAgentSchedulerStatus): muster.v1.AgentSchedulerStatus;

            /**
             * Encodes the specified AgentSchedulerStatus message. Does not implicitly {@link muster.v1.AgentSchedulerStatus.verify|verify} messages.
             * @param message AgentSchedulerStatus message or plain object to encode
             * @param [writer] Writer to encode to
             * @returns Writer
             */
            public static encode(message: muster.v1.IAgentSchedulerStatus, writer?: $protobuf.Writer): $protobuf.Writer;

            /**
             * Decodes an AgentSchedulerStatus message from the specified reader or buffer.
             * @param reader Reader or buffer to decode from
             * @param [length] Message length if known beforehand
             * @returns AgentSchedulerStatus
             * @throws {Error} If the payload is not a reader or valid buffer
             * @throws {$protobuf.util.ProtocolError} If required fields are missing
             */
            public static decode(reader: ($protobuf.Reader|Uint8Array), length?: number): muster.v1.AgentSchedulerStatus;

            /**
             * Gets the default type url for AgentSchedulerStatus
             * @param [typeUrlPrefix] your custom typeUrlPrefix(default "type.googleapis.com")
             * @returns The default type url
             */
            public static getTypeUrl(typeUrlPrefix?: string): string;
        }

        /** Properties of an AgentDispatchRequest. */
        interface IAgentDispatchRequest {

            /** AgentDispatchRequest grant */
            grant?: (muster.v1.IAgentDispatchGrant|null);

            /** AgentDispatchRequest revoke */
            revoke?: (muster.v1.IAgentDispatchName|null);

            /** AgentDispatchRequest status */
            status?: (muster.v1.IAgentDispatchName|null);

            /** AgentDispatchRequest create */
            create?: (muster.v1.IAgentDispatchCreate|null);

            /** AgentDispatchRequest send */
            send?: (muster.v1.IAgentDispatchSend|null);
        }

        /** Represents an AgentDispatchRequest. */
        class AgentDispatchRequest implements IAgentDispatchRequest {

            /**
             * Constructs a new AgentDispatchRequest.
             * @param [properties] Properties to set
             */
            constructor(properties?: muster.v1.IAgentDispatchRequest);

            /** AgentDispatchRequest grant. */
            public grant?: (muster.v1.IAgentDispatchGrant|null);

            /** AgentDispatchRequest revoke. */
            public revoke?: (muster.v1.IAgentDispatchName|null);

            /** AgentDispatchRequest status. */
            public status?: (muster.v1.IAgentDispatchName|null);

            /** AgentDispatchRequest create. */
            public create?: (muster.v1.IAgentDispatchCreate|null);

            /** AgentDispatchRequest send. */
            public send?: (muster.v1.IAgentDispatchSend|null);

            /** AgentDispatchRequest action. */
            public action?: ("grant"|"revoke"|"status"|"create"|"send");

            /**
             * Creates a new AgentDispatchRequest instance using the specified properties.
             * @param [properties] Properties to set
             * @returns AgentDispatchRequest instance
             */
            public static create(properties?: muster.v1.IAgentDispatchRequest): muster.v1.AgentDispatchRequest;

            /**
             * Encodes the specified AgentDispatchRequest message. Does not implicitly {@link muster.v1.AgentDispatchRequest.verify|verify} messages.
             * @param message AgentDispatchRequest message or plain object to encode
             * @param [writer] Writer to encode to
             * @returns Writer
             */
            public static encode(message: muster.v1.IAgentDispatchRequest, writer?: $protobuf.Writer): $protobuf.Writer;

            /**
             * Decodes an AgentDispatchRequest message from the specified reader or buffer.
             * @param reader Reader or buffer to decode from
             * @param [length] Message length if known beforehand
             * @returns AgentDispatchRequest
             * @throws {Error} If the payload is not a reader or valid buffer
             * @throws {$protobuf.util.ProtocolError} If required fields are missing
             */
            public static decode(reader: ($protobuf.Reader|Uint8Array), length?: number): muster.v1.AgentDispatchRequest;

            /**
             * Gets the default type url for AgentDispatchRequest
             * @param [typeUrlPrefix] your custom typeUrlPrefix(default "type.googleapis.com")
             * @returns The default type url
             */
            public static getTypeUrl(typeUrlPrefix?: string): string;
        }

        /** Properties of an AgentDispatchGrant. */
        interface IAgentDispatchGrant {

            /** AgentDispatchGrant name */
            name?: (string|null);

            /** AgentDispatchGrant providers */
            providers?: (string[]|null);

            /** AgentDispatchGrant roots */
            roots?: (string[]|null);

            /** AgentDispatchGrant ttlSeconds */
            ttlSeconds?: (number|Long|null);
        }

        /** Represents an AgentDispatchGrant. */
        class AgentDispatchGrant implements IAgentDispatchGrant {

            /**
             * Constructs a new AgentDispatchGrant.
             * @param [properties] Properties to set
             */
            constructor(properties?: muster.v1.IAgentDispatchGrant);

            /** AgentDispatchGrant name. */
            public name: string;

            /** AgentDispatchGrant providers. */
            public providers: string[];

            /** AgentDispatchGrant roots. */
            public roots: string[];

            /** AgentDispatchGrant ttlSeconds. */
            public ttlSeconds: (number|Long);

            /**
             * Creates a new AgentDispatchGrant instance using the specified properties.
             * @param [properties] Properties to set
             * @returns AgentDispatchGrant instance
             */
            public static create(properties?: muster.v1.IAgentDispatchGrant): muster.v1.AgentDispatchGrant;

            /**
             * Encodes the specified AgentDispatchGrant message. Does not implicitly {@link muster.v1.AgentDispatchGrant.verify|verify} messages.
             * @param message AgentDispatchGrant message or plain object to encode
             * @param [writer] Writer to encode to
             * @returns Writer
             */
            public static encode(message: muster.v1.IAgentDispatchGrant, writer?: $protobuf.Writer): $protobuf.Writer;

            /**
             * Decodes an AgentDispatchGrant message from the specified reader or buffer.
             * @param reader Reader or buffer to decode from
             * @param [length] Message length if known beforehand
             * @returns AgentDispatchGrant
             * @throws {Error} If the payload is not a reader or valid buffer
             * @throws {$protobuf.util.ProtocolError} If required fields are missing
             */
            public static decode(reader: ($protobuf.Reader|Uint8Array), length?: number): muster.v1.AgentDispatchGrant;

            /**
             * Gets the default type url for AgentDispatchGrant
             * @param [typeUrlPrefix] your custom typeUrlPrefix(default "type.googleapis.com")
             * @returns The default type url
             */
            public static getTypeUrl(typeUrlPrefix?: string): string;
        }

        /** Properties of an AgentDispatchName. */
        interface IAgentDispatchName {

            /** AgentDispatchName name */
            name?: (string|null);
        }

        /** Represents an AgentDispatchName. */
        class AgentDispatchName implements IAgentDispatchName {

            /**
             * Constructs a new AgentDispatchName.
             * @param [properties] Properties to set
             */
            constructor(properties?: muster.v1.IAgentDispatchName);

            /** AgentDispatchName name. */
            public name: string;

            /**
             * Creates a new AgentDispatchName instance using the specified properties.
             * @param [properties] Properties to set
             * @returns AgentDispatchName instance
             */
            public static create(properties?: muster.v1.IAgentDispatchName): muster.v1.AgentDispatchName;

            /**
             * Encodes the specified AgentDispatchName message. Does not implicitly {@link muster.v1.AgentDispatchName.verify|verify} messages.
             * @param message AgentDispatchName message or plain object to encode
             * @param [writer] Writer to encode to
             * @returns Writer
             */
            public static encode(message: muster.v1.IAgentDispatchName, writer?: $protobuf.Writer): $protobuf.Writer;

            /**
             * Decodes an AgentDispatchName message from the specified reader or buffer.
             * @param reader Reader or buffer to decode from
             * @param [length] Message length if known beforehand
             * @returns AgentDispatchName
             * @throws {Error} If the payload is not a reader or valid buffer
             * @throws {$protobuf.util.ProtocolError} If required fields are missing
             */
            public static decode(reader: ($protobuf.Reader|Uint8Array), length?: number): muster.v1.AgentDispatchName;

            /**
             * Gets the default type url for AgentDispatchName
             * @param [typeUrlPrefix] your custom typeUrlPrefix(default "type.googleapis.com")
             * @returns The default type url
             */
            public static getTypeUrl(typeUrlPrefix?: string): string;
        }

        /** Properties of an AgentDispatchCreate. */
        interface IAgentDispatchCreate {

            /** AgentDispatchCreate grant */
            grant?: (string|null);

            /** AgentDispatchCreate request */
            request?: (muster.v1.IAgentNativeCreateRequest|null);
        }

        /** Represents an AgentDispatchCreate. */
        class AgentDispatchCreate implements IAgentDispatchCreate {

            /**
             * Constructs a new AgentDispatchCreate.
             * @param [properties] Properties to set
             */
            constructor(properties?: muster.v1.IAgentDispatchCreate);

            /** AgentDispatchCreate grant. */
            public grant: string;

            /** AgentDispatchCreate request. */
            public request?: (muster.v1.IAgentNativeCreateRequest|null);

            /**
             * Creates a new AgentDispatchCreate instance using the specified properties.
             * @param [properties] Properties to set
             * @returns AgentDispatchCreate instance
             */
            public static create(properties?: muster.v1.IAgentDispatchCreate): muster.v1.AgentDispatchCreate;

            /**
             * Encodes the specified AgentDispatchCreate message. Does not implicitly {@link muster.v1.AgentDispatchCreate.verify|verify} messages.
             * @param message AgentDispatchCreate message or plain object to encode
             * @param [writer] Writer to encode to
             * @returns Writer
             */
            public static encode(message: muster.v1.IAgentDispatchCreate, writer?: $protobuf.Writer): $protobuf.Writer;

            /**
             * Decodes an AgentDispatchCreate message from the specified reader or buffer.
             * @param reader Reader or buffer to decode from
             * @param [length] Message length if known beforehand
             * @returns AgentDispatchCreate
             * @throws {Error} If the payload is not a reader or valid buffer
             * @throws {$protobuf.util.ProtocolError} If required fields are missing
             */
            public static decode(reader: ($protobuf.Reader|Uint8Array), length?: number): muster.v1.AgentDispatchCreate;

            /**
             * Gets the default type url for AgentDispatchCreate
             * @param [typeUrlPrefix] your custom typeUrlPrefix(default "type.googleapis.com")
             * @returns The default type url
             */
            public static getTypeUrl(typeUrlPrefix?: string): string;
        }

        /** Properties of an AgentDispatchSend. */
        interface IAgentDispatchSend {

            /** AgentDispatchSend grant */
            grant?: (string|null);

            /** AgentDispatchSend request */
            request?: (muster.v1.IAgentSendRequest|null);
        }

        /** Represents an AgentDispatchSend. */
        class AgentDispatchSend implements IAgentDispatchSend {

            /**
             * Constructs a new AgentDispatchSend.
             * @param [properties] Properties to set
             */
            constructor(properties?: muster.v1.IAgentDispatchSend);

            /** AgentDispatchSend grant. */
            public grant: string;

            /** AgentDispatchSend request. */
            public request?: (muster.v1.IAgentSendRequest|null);

            /**
             * Creates a new AgentDispatchSend instance using the specified properties.
             * @param [properties] Properties to set
             * @returns AgentDispatchSend instance
             */
            public static create(properties?: muster.v1.IAgentDispatchSend): muster.v1.AgentDispatchSend;

            /**
             * Encodes the specified AgentDispatchSend message. Does not implicitly {@link muster.v1.AgentDispatchSend.verify|verify} messages.
             * @param message AgentDispatchSend message or plain object to encode
             * @param [writer] Writer to encode to
             * @returns Writer
             */
            public static encode(message: muster.v1.IAgentDispatchSend, writer?: $protobuf.Writer): $protobuf.Writer;

            /**
             * Decodes an AgentDispatchSend message from the specified reader or buffer.
             * @param reader Reader or buffer to decode from
             * @param [length] Message length if known beforehand
             * @returns AgentDispatchSend
             * @throws {Error} If the payload is not a reader or valid buffer
             * @throws {$protobuf.util.ProtocolError} If required fields are missing
             */
            public static decode(reader: ($protobuf.Reader|Uint8Array), length?: number): muster.v1.AgentDispatchSend;

            /**
             * Gets the default type url for AgentDispatchSend
             * @param [typeUrlPrefix] your custom typeUrlPrefix(default "type.googleapis.com")
             * @returns The default type url
             */
            public static getTypeUrl(typeUrlPrefix?: string): string;
        }

        /** Properties of an AgentDispatchStatus. */
        interface IAgentDispatchStatus {

            /** AgentDispatchStatus name */
            name?: (string|null);

            /** AgentDispatchStatus providers */
            providers?: (string[]|null);

            /** AgentDispatchStatus roots */
            roots?: (string[]|null);

            /** AgentDispatchStatus issuedUnixMs */
            issuedUnixMs?: (number|Long|null);

            /** AgentDispatchStatus expiresUnixMs */
            expiresUnixMs?: (number|Long|null);

            /** AgentDispatchStatus revokedUnixMs */
            revokedUnixMs?: (number|Long|null);

            /** AgentDispatchStatus live */
            live?: (boolean|null);

            /** AgentDispatchStatus sessions */
            sessions?: (number|null);

            /** AgentDispatchStatus lockedLastHour */
            lockedLastHour?: (number|null);

            /** AgentDispatchStatus records */
            records?: (number|null);

            /** AgentDispatchStatus unknown */
            unknown?: (number|null);
        }

        /** Represents an AgentDispatchStatus. */
        class AgentDispatchStatus implements IAgentDispatchStatus {

            /**
             * Constructs a new AgentDispatchStatus.
             * @param [properties] Properties to set
             */
            constructor(properties?: muster.v1.IAgentDispatchStatus);

            /** AgentDispatchStatus name. */
            public name: string;

            /** AgentDispatchStatus providers. */
            public providers: string[];

            /** AgentDispatchStatus roots. */
            public roots: string[];

            /** AgentDispatchStatus issuedUnixMs. */
            public issuedUnixMs: (number|Long);

            /** AgentDispatchStatus expiresUnixMs. */
            public expiresUnixMs: (number|Long);

            /** AgentDispatchStatus revokedUnixMs. */
            public revokedUnixMs: (number|Long);

            /** AgentDispatchStatus live. */
            public live: boolean;

            /** AgentDispatchStatus sessions. */
            public sessions: number;

            /** AgentDispatchStatus lockedLastHour. */
            public lockedLastHour: number;

            /** AgentDispatchStatus records. */
            public records: number;

            /** AgentDispatchStatus unknown. */
            public unknown: number;

            /**
             * Creates a new AgentDispatchStatus instance using the specified properties.
             * @param [properties] Properties to set
             * @returns AgentDispatchStatus instance
             */
            public static create(properties?: muster.v1.IAgentDispatchStatus): muster.v1.AgentDispatchStatus;

            /**
             * Encodes the specified AgentDispatchStatus message. Does not implicitly {@link muster.v1.AgentDispatchStatus.verify|verify} messages.
             * @param message AgentDispatchStatus message or plain object to encode
             * @param [writer] Writer to encode to
             * @returns Writer
             */
            public static encode(message: muster.v1.IAgentDispatchStatus, writer?: $protobuf.Writer): $protobuf.Writer;

            /**
             * Decodes an AgentDispatchStatus message from the specified reader or buffer.
             * @param reader Reader or buffer to decode from
             * @param [length] Message length if known beforehand
             * @returns AgentDispatchStatus
             * @throws {Error} If the payload is not a reader or valid buffer
             * @throws {$protobuf.util.ProtocolError} If required fields are missing
             */
            public static decode(reader: ($protobuf.Reader|Uint8Array), length?: number): muster.v1.AgentDispatchStatus;

            /**
             * Gets the default type url for AgentDispatchStatus
             * @param [typeUrlPrefix] your custom typeUrlPrefix(default "type.googleapis.com")
             * @returns The default type url
             */
            public static getTypeUrl(typeUrlPrefix?: string): string;
        }
    }

    /** Namespace app. */
    namespace app {

        /** Properties of an Intent. */
        interface IIntent {

            /** Intent refresh */
            refresh?: (muster.app.IRefresh|null);

            /** Intent navigate */
            navigate?: (muster.app.INavigate|null);

            /** Intent dismiss */
            dismiss?: (muster.app.IDismiss|null);

            /** Intent createNetwork */
            createNetwork?: (muster.app.ICreateNetwork|null);

            /** Intent showInvite */
            showInvite?: (muster.app.IShowInvite|null);

            /** Intent joinNetwork */
            joinNetwork?: (muster.app.IJoinNetwork|null);

            /** Intent decideJoin */
            decideJoin?: (muster.app.IDecideJoin|null);

            /** Intent removeDevice */
            removeDevice?: (muster.app.IRemoveDevice|null);

            /** Intent setMemberPresence */
            setMemberPresence?: (muster.v1.INetworkPresenceRequest|null);

            /** Intent setScopes */
            setScopes?: (muster.app.ISetScopes|null);

            /** Intent renameDevice */
            renameDevice?: (muster.v1.INetworkRenameRequest|null);

            /** Intent setNetworkAccessMode */
            setNetworkAccessMode?: (muster.v1.INetworkSetAccessModeRequest|null);

            /** Intent setPolicy */
            setPolicy?: (muster.app.ISetPolicy|null);

            /** Intent editApplicationAccess */
            editApplicationAccess?: (muster.app.IEditApplicationAccess|null);

            /** Intent selectDevice */
            selectDevice?: (muster.app.ISelectDevice|null);

            /** Intent setRelay */
            setRelay?: (muster.app.ISetRelay|null);

            /** Intent requestAccessibility */
            requestAccessibility?: (muster.app.IRequestAccessibility|null);

            /** Intent requestScreenRecording */
            requestScreenRecording?: (muster.app.IRequestScreenRecording|null);

            /** Intent openBrowser */
            openBrowser?: (muster.app.IOpenBrowser|null);

            /** Intent browserSetup */
            browserSetup?: (muster.app.IBrowserSetup|null);

            /** Intent browserRun */
            browserRun?: (muster.app.IBrowserRun|null);

            /** Intent setRequireLockedUseAuth */
            setRequireLockedUseAuth?: (boolean|null);

            /** Intent setCover */
            setCover?: (muster.app.ISetCover|null);

            /** Intent setBlackout */
            setBlackout?: (muster.app.ISetCover|null);

            /** Intent cancelLockedUse */
            cancelLockedUse?: (muster.app.ICancelLockedUse|null);

            /** Intent setDeviceLockedUse */
            setDeviceLockedUse?: (muster.app.ISetDeviceLockedUse|null);

            /** Intent desktopSetupAction */
            desktopSetupAction?: (muster.app.IDesktopSetupAction|null);

            /** Intent desktopSession */
            desktopSession?: (muster.v1.IDesktopSessionRequest|null);

            /** Intent setDesktopStreamSettings */
            setDesktopStreamSettings?: (muster.v1.IDesktopStreamSettings|null);

            /** Intent openRemote */
            openRemote?: (muster.app.ISelectDevice|null);

            /** Intent endDesktopSession */
            endDesktopSession?: (string|null);

            /** Intent desktopUpdateAction */
            desktopUpdateAction?: (muster.app.IDesktopUpdateAction|null);

            /** Intent multica */
            multica?: (muster.v1.IMulticaRequest|null);

            /** Intent multicaBrowse */
            multicaBrowse?: (muster.v1.IMulticaBrowseRequest|null);

            /** Intent multicaSelect */
            multicaSelect?: (muster.app.IMulticaSelect|null);

            /** Intent multicaService */
            multicaService?: (muster.v1.IMulticaServiceRequest|null);

            /** Intent multicaMutation */
            multicaMutation?: (muster.v1.IMulticaMutation|null);

            /** Intent multicaMutationAcknowledge */
            multicaMutationAcknowledge?: (boolean|null);

            /** Intent vision */
            vision?: (muster.v1.IVisionRequest|null);

            /** Intent voiceInput */
            voiceInput?: (muster.v1.IVoiceInputRequest|null);

            /** Intent voiceTranscribe */
            voiceTranscribe?: (muster.app.IVoiceTranscribe|null);

            /** Intent openAgents */
            openAgents?: (muster.app.IOpenAgents|null);

            /** Intent agentCatalogAction */
            agentCatalogAction?: (muster.app.IAgentCatalogAction|null);

            /** Intent agentOrganize */
            agentOrganize?: (muster.app.IAgentOrganize|null);

            /** Intent orcaCreate */
            orcaCreate?: (muster.app.IOrcaCreate|null);

            /** Intent openAgent */
            openAgent?: (muster.app.IOpenAgent|null);

            /** Intent agentSend */
            agentSend?: (muster.app.IAgentSend|null);

            /** Intent resolveAgentSend */
            resolveAgentSend?: (muster.app.IResolveAgentSend|null);

            /** Intent agentRespond */
            agentRespond?: (muster.app.IAgentRespond|null);

            /** Intent agentInterrupt */
            agentInterrupt?: (muster.app.IAgentInterrupt|null);

            /** Intent agentLoadEarlier */
            agentLoadEarlier?: (muster.app.IAgentLoadEarlier|null);

            /** Intent openDesktopChats */
            openDesktopChats?: (muster.app.IOpenDesktopChats|null);

            /** Intent desktopChatOpen */
            desktopChatOpen?: (muster.app.IDesktopChatOpen|null);

            /** Intent chatOptionsLoad */
            chatOptionsLoad?: (muster.app.IChatOptionsLoad|null);

            /** Intent chatSetOptions */
            chatSetOptions?: (muster.app.IChatSetOptions|null);

            /** Intent composerAction */
            composerAction?: (muster.app.IComposerAction|null);

            /** Intent uploadDiagnostics */
            uploadDiagnostics?: (muster.app.IUploadDiagnostics|null);

            /** Intent sideChatAction */
            sideChatAction?: (muster.app.ISideChatAction|null);

            /** Intent composerComplete */
            composerComplete?: (muster.app.IComposerComplete|null);

            /** Intent openTerminals */
            openTerminals?: (muster.app.IOpenTerminals|null);

            /** Intent openTerminal */
            openTerminal?: (muster.app.IOpenTerminal|null);

            /** Intent terminalKey */
            terminalKey?: (muster.app.ITerminalKey|null);

            /** Intent terminalText */
            terminalText?: (muster.app.ITerminalText|null);

            /** Intent terminalCreate */
            terminalCreate?: (muster.app.ITerminalCreate|null);

            /** Intent terminalResize */
            terminalResize?: (muster.app.ITerminalResize|null);

            /** Intent openSsh */
            openSsh?: (muster.app.IOpenSsh|null);

            /** Intent closeTerminal */
            closeTerminal?: (muster.app.ICloseTerminal|null);

            /** Intent terminalPaste */
            terminalPaste?: (muster.app.ITerminalPaste|null);

            /** Intent sessionTerminalAction */
            sessionTerminalAction?: (muster.app.ISessionTerminalAction|null);

            /** Intent requestTerminalAuthorization */
            requestTerminalAuthorization?: (muster.app.IRequestTerminalAuthorization|null);

            /** Intent codeAction */
            codeAction?: (muster.app.ICodeAction|null);

            /** Intent openFiles */
            openFiles?: (muster.app.IOpenFiles|null);

            /** Intent openFile */
            openFile?: (muster.app.IOpenFile|null);

            /** Intent openGit */
            openGit?: (muster.app.IOpenGit|null);

            /** Intent openChange */
            openChange?: (muster.app.IOpenChange|null);

            /** Intent openFileLink */
            openFileLink?: (muster.app.IOpenFileLink|null);

            /** Intent setPushToken */
            setPushToken?: (muster.app.ISetPushToken|null);

            /** Intent sessionViewApplied */
            sessionViewApplied?: (muster.app.ISessionViewApplied|null);

            /** Intent nativeCreate */
            nativeCreate?: (muster.app.INativeCreate|null);

            /** Intent agentLoadWork */
            agentLoadWork?: (muster.app.IAgentLoadWork|null);

            /** Intent fileGuard */
            fileGuard?: (muster.app.IFileGuardAction|null);
        }

        /** Represents an Intent. */
        class Intent implements IIntent {

            /**
             * Constructs a new Intent.
             * @param [properties] Properties to set
             */
            constructor(properties?: muster.app.IIntent);

            /** Intent refresh. */
            public refresh?: (muster.app.IRefresh|null);

            /** Intent navigate. */
            public navigate?: (muster.app.INavigate|null);

            /** Intent dismiss. */
            public dismiss?: (muster.app.IDismiss|null);

            /** Intent createNetwork. */
            public createNetwork?: (muster.app.ICreateNetwork|null);

            /** Intent showInvite. */
            public showInvite?: (muster.app.IShowInvite|null);

            /** Intent joinNetwork. */
            public joinNetwork?: (muster.app.IJoinNetwork|null);

            /** Intent decideJoin. */
            public decideJoin?: (muster.app.IDecideJoin|null);

            /** Intent removeDevice. */
            public removeDevice?: (muster.app.IRemoveDevice|null);

            /** Intent setMemberPresence. */
            public setMemberPresence?: (muster.v1.INetworkPresenceRequest|null);

            /** Intent setScopes. */
            public setScopes?: (muster.app.ISetScopes|null);

            /** Intent renameDevice. */
            public renameDevice?: (muster.v1.INetworkRenameRequest|null);

            /** Intent setNetworkAccessMode. */
            public setNetworkAccessMode?: (muster.v1.INetworkSetAccessModeRequest|null);

            /** Intent setPolicy. */
            public setPolicy?: (muster.app.ISetPolicy|null);

            /** Intent editApplicationAccess. */
            public editApplicationAccess?: (muster.app.IEditApplicationAccess|null);

            /** Intent selectDevice. */
            public selectDevice?: (muster.app.ISelectDevice|null);

            /** Intent setRelay. */
            public setRelay?: (muster.app.ISetRelay|null);

            /** Intent requestAccessibility. */
            public requestAccessibility?: (muster.app.IRequestAccessibility|null);

            /** Intent requestScreenRecording. */
            public requestScreenRecording?: (muster.app.IRequestScreenRecording|null);

            /** Intent openBrowser. */
            public openBrowser?: (muster.app.IOpenBrowser|null);

            /** Intent browserSetup. */
            public browserSetup?: (muster.app.IBrowserSetup|null);

            /** Intent browserRun. */
            public browserRun?: (muster.app.IBrowserRun|null);

            /** Intent setRequireLockedUseAuth. */
            public setRequireLockedUseAuth?: (boolean|null);

            /** Intent setCover. */
            public setCover?: (muster.app.ISetCover|null);

            /** Intent setBlackout. */
            public setBlackout?: (muster.app.ISetCover|null);

            /** Intent cancelLockedUse. */
            public cancelLockedUse?: (muster.app.ICancelLockedUse|null);

            /** Intent setDeviceLockedUse. */
            public setDeviceLockedUse?: (muster.app.ISetDeviceLockedUse|null);

            /** Intent desktopSetupAction. */
            public desktopSetupAction?: (muster.app.IDesktopSetupAction|null);

            /** Intent desktopSession. */
            public desktopSession?: (muster.v1.IDesktopSessionRequest|null);

            /** Intent setDesktopStreamSettings. */
            public setDesktopStreamSettings?: (muster.v1.IDesktopStreamSettings|null);

            /** Intent openRemote. */
            public openRemote?: (muster.app.ISelectDevice|null);

            /** Intent endDesktopSession. */
            public endDesktopSession?: (string|null);

            /** Intent desktopUpdateAction. */
            public desktopUpdateAction?: (muster.app.IDesktopUpdateAction|null);

            /** Intent multica. */
            public multica?: (muster.v1.IMulticaRequest|null);

            /** Intent multicaBrowse. */
            public multicaBrowse?: (muster.v1.IMulticaBrowseRequest|null);

            /** Intent multicaSelect. */
            public multicaSelect?: (muster.app.IMulticaSelect|null);

            /** Intent multicaService. */
            public multicaService?: (muster.v1.IMulticaServiceRequest|null);

            /** Intent multicaMutation. */
            public multicaMutation?: (muster.v1.IMulticaMutation|null);

            /** Intent multicaMutationAcknowledge. */
            public multicaMutationAcknowledge?: (boolean|null);

            /** Intent vision. */
            public vision?: (muster.v1.IVisionRequest|null);

            /** Intent voiceInput. */
            public voiceInput?: (muster.v1.IVoiceInputRequest|null);

            /** Intent voiceTranscribe. */
            public voiceTranscribe?: (muster.app.IVoiceTranscribe|null);

            /** Intent openAgents. */
            public openAgents?: (muster.app.IOpenAgents|null);

            /** Intent agentCatalogAction. */
            public agentCatalogAction?: (muster.app.IAgentCatalogAction|null);

            /** Intent agentOrganize. */
            public agentOrganize?: (muster.app.IAgentOrganize|null);

            /** Intent orcaCreate. */
            public orcaCreate?: (muster.app.IOrcaCreate|null);

            /** Intent openAgent. */
            public openAgent?: (muster.app.IOpenAgent|null);

            /** Intent agentSend. */
            public agentSend?: (muster.app.IAgentSend|null);

            /** Intent resolveAgentSend. */
            public resolveAgentSend?: (muster.app.IResolveAgentSend|null);

            /** Intent agentRespond. */
            public agentRespond?: (muster.app.IAgentRespond|null);

            /** Intent agentInterrupt. */
            public agentInterrupt?: (muster.app.IAgentInterrupt|null);

            /** Intent agentLoadEarlier. */
            public agentLoadEarlier?: (muster.app.IAgentLoadEarlier|null);

            /** Intent openDesktopChats. */
            public openDesktopChats?: (muster.app.IOpenDesktopChats|null);

            /** Intent desktopChatOpen. */
            public desktopChatOpen?: (muster.app.IDesktopChatOpen|null);

            /** Intent chatOptionsLoad. */
            public chatOptionsLoad?: (muster.app.IChatOptionsLoad|null);

            /** Intent chatSetOptions. */
            public chatSetOptions?: (muster.app.IChatSetOptions|null);

            /** Intent composerAction. */
            public composerAction?: (muster.app.IComposerAction|null);

            /** Intent uploadDiagnostics. */
            public uploadDiagnostics?: (muster.app.IUploadDiagnostics|null);

            /** Intent sideChatAction. */
            public sideChatAction?: (muster.app.ISideChatAction|null);

            /** Intent composerComplete. */
            public composerComplete?: (muster.app.IComposerComplete|null);

            /** Intent openTerminals. */
            public openTerminals?: (muster.app.IOpenTerminals|null);

            /** Intent openTerminal. */
            public openTerminal?: (muster.app.IOpenTerminal|null);

            /** Intent terminalKey. */
            public terminalKey?: (muster.app.ITerminalKey|null);

            /** Intent terminalText. */
            public terminalText?: (muster.app.ITerminalText|null);

            /** Intent terminalCreate. */
            public terminalCreate?: (muster.app.ITerminalCreate|null);

            /** Intent terminalResize. */
            public terminalResize?: (muster.app.ITerminalResize|null);

            /** Intent openSsh. */
            public openSsh?: (muster.app.IOpenSsh|null);

            /** Intent closeTerminal. */
            public closeTerminal?: (muster.app.ICloseTerminal|null);

            /** Intent terminalPaste. */
            public terminalPaste?: (muster.app.ITerminalPaste|null);

            /** Intent sessionTerminalAction. */
            public sessionTerminalAction?: (muster.app.ISessionTerminalAction|null);

            /** Intent requestTerminalAuthorization. */
            public requestTerminalAuthorization?: (muster.app.IRequestTerminalAuthorization|null);

            /** Intent codeAction. */
            public codeAction?: (muster.app.ICodeAction|null);

            /** Intent openFiles. */
            public openFiles?: (muster.app.IOpenFiles|null);

            /** Intent openFile. */
            public openFile?: (muster.app.IOpenFile|null);

            /** Intent openGit. */
            public openGit?: (muster.app.IOpenGit|null);

            /** Intent openChange. */
            public openChange?: (muster.app.IOpenChange|null);

            /** Intent openFileLink. */
            public openFileLink?: (muster.app.IOpenFileLink|null);

            /** Intent setPushToken. */
            public setPushToken?: (muster.app.ISetPushToken|null);

            /** Intent sessionViewApplied. */
            public sessionViewApplied?: (muster.app.ISessionViewApplied|null);

            /** Intent nativeCreate. */
            public nativeCreate?: (muster.app.INativeCreate|null);

            /** Intent agentLoadWork. */
            public agentLoadWork?: (muster.app.IAgentLoadWork|null);

            /** Intent fileGuard. */
            public fileGuard?: (muster.app.IFileGuardAction|null);

            /** Intent it. */
            public it?: ("refresh"|"navigate"|"dismiss"|"createNetwork"|"showInvite"|"joinNetwork"|"decideJoin"|"removeDevice"|"setMemberPresence"|"setScopes"|"renameDevice"|"setNetworkAccessMode"|"setPolicy"|"editApplicationAccess"|"selectDevice"|"setRelay"|"requestAccessibility"|"requestScreenRecording"|"openBrowser"|"browserSetup"|"browserRun"|"setRequireLockedUseAuth"|"setCover"|"setBlackout"|"cancelLockedUse"|"setDeviceLockedUse"|"desktopSetupAction"|"desktopSession"|"setDesktopStreamSettings"|"openRemote"|"endDesktopSession"|"desktopUpdateAction"|"multica"|"multicaBrowse"|"multicaSelect"|"multicaService"|"multicaMutation"|"multicaMutationAcknowledge"|"vision"|"voiceInput"|"voiceTranscribe"|"openAgents"|"agentCatalogAction"|"agentOrganize"|"orcaCreate"|"openAgent"|"agentSend"|"resolveAgentSend"|"agentRespond"|"agentInterrupt"|"agentLoadEarlier"|"openDesktopChats"|"desktopChatOpen"|"chatOptionsLoad"|"chatSetOptions"|"composerAction"|"uploadDiagnostics"|"sideChatAction"|"composerComplete"|"openTerminals"|"openTerminal"|"terminalKey"|"terminalText"|"terminalCreate"|"terminalResize"|"openSsh"|"closeTerminal"|"terminalPaste"|"sessionTerminalAction"|"requestTerminalAuthorization"|"codeAction"|"openFiles"|"openFile"|"openGit"|"openChange"|"openFileLink"|"setPushToken"|"sessionViewApplied"|"nativeCreate"|"agentLoadWork"|"fileGuard");

            /**
             * Creates a new Intent instance using the specified properties.
             * @param [properties] Properties to set
             * @returns Intent instance
             */
            public static create(properties?: muster.app.IIntent): muster.app.Intent;

            /**
             * Encodes the specified Intent message. Does not implicitly {@link muster.app.Intent.verify|verify} messages.
             * @param message Intent message or plain object to encode
             * @param [writer] Writer to encode to
             * @returns Writer
             */
            public static encode(message: muster.app.IIntent, writer?: $protobuf.Writer): $protobuf.Writer;

            /**
             * Decodes an Intent message from the specified reader or buffer.
             * @param reader Reader or buffer to decode from
             * @param [length] Message length if known beforehand
             * @returns Intent
             * @throws {Error} If the payload is not a reader or valid buffer
             * @throws {$protobuf.util.ProtocolError} If required fields are missing
             */
            public static decode(reader: ($protobuf.Reader|Uint8Array), length?: number): muster.app.Intent;

            /**
             * Gets the default type url for Intent
             * @param [typeUrlPrefix] your custom typeUrlPrefix(default "type.googleapis.com")
             * @returns The default type url
             */
            public static getTypeUrl(typeUrlPrefix?: string): string;
        }

        /** Properties of a VoiceTranscribe. */
        interface IVoiceTranscribe {

            /** VoiceTranscribe id */
            id?: (string|null);

            /** VoiceTranscribe audio */
            audio?: (Uint8Array|null);

            /** VoiceTranscribe mediaType */
            mediaType?: (string|null);
        }

        /** Represents a VoiceTranscribe. */
        class VoiceTranscribe implements IVoiceTranscribe {

            /**
             * Constructs a new VoiceTranscribe.
             * @param [properties] Properties to set
             */
            constructor(properties?: muster.app.IVoiceTranscribe);

            /** VoiceTranscribe id. */
            public id: string;

            /** VoiceTranscribe audio. */
            public audio: Uint8Array;

            /** VoiceTranscribe mediaType. */
            public mediaType: string;

            /**
             * Creates a new VoiceTranscribe instance using the specified properties.
             * @param [properties] Properties to set
             * @returns VoiceTranscribe instance
             */
            public static create(properties?: muster.app.IVoiceTranscribe): muster.app.VoiceTranscribe;

            /**
             * Encodes the specified VoiceTranscribe message. Does not implicitly {@link muster.app.VoiceTranscribe.verify|verify} messages.
             * @param message VoiceTranscribe message or plain object to encode
             * @param [writer] Writer to encode to
             * @returns Writer
             */
            public static encode(message: muster.app.IVoiceTranscribe, writer?: $protobuf.Writer): $protobuf.Writer;

            /**
             * Decodes a VoiceTranscribe message from the specified reader or buffer.
             * @param reader Reader or buffer to decode from
             * @param [length] Message length if known beforehand
             * @returns VoiceTranscribe
             * @throws {Error} If the payload is not a reader or valid buffer
             * @throws {$protobuf.util.ProtocolError} If required fields are missing
             */
            public static decode(reader: ($protobuf.Reader|Uint8Array), length?: number): muster.app.VoiceTranscribe;

            /**
             * Gets the default type url for VoiceTranscribe
             * @param [typeUrlPrefix] your custom typeUrlPrefix(default "type.googleapis.com")
             * @returns The default type url
             */
            public static getTypeUrl(typeUrlPrefix?: string): string;
        }

        /** Properties of a SessionViewApplied. */
        interface ISessionViewApplied {

            /** SessionViewApplied traceId */
            traceId?: (string|null);

            /** SessionViewApplied historyReady */
            historyReady?: (boolean|null);

            /** SessionViewApplied decodedOnly */
            decodedOnly?: (boolean|null);

            /** SessionViewApplied decodeUs */
            decodeUs?: (number|Long|null);

            /** SessionViewApplied queueUs */
            queueUs?: (number|Long|null);

            /** SessionViewApplied applyUs */
            applyUs?: (number|Long|null);
        }

        /** Represents a SessionViewApplied. */
        class SessionViewApplied implements ISessionViewApplied {

            /**
             * Constructs a new SessionViewApplied.
             * @param [properties] Properties to set
             */
            constructor(properties?: muster.app.ISessionViewApplied);

            /** SessionViewApplied traceId. */
            public traceId: string;

            /** SessionViewApplied historyReady. */
            public historyReady: boolean;

            /** SessionViewApplied decodedOnly. */
            public decodedOnly: boolean;

            /** SessionViewApplied decodeUs. */
            public decodeUs: (number|Long);

            /** SessionViewApplied queueUs. */
            public queueUs: (number|Long);

            /** SessionViewApplied applyUs. */
            public applyUs: (number|Long);

            /**
             * Creates a new SessionViewApplied instance using the specified properties.
             * @param [properties] Properties to set
             * @returns SessionViewApplied instance
             */
            public static create(properties?: muster.app.ISessionViewApplied): muster.app.SessionViewApplied;

            /**
             * Encodes the specified SessionViewApplied message. Does not implicitly {@link muster.app.SessionViewApplied.verify|verify} messages.
             * @param message SessionViewApplied message or plain object to encode
             * @param [writer] Writer to encode to
             * @returns Writer
             */
            public static encode(message: muster.app.ISessionViewApplied, writer?: $protobuf.Writer): $protobuf.Writer;

            /**
             * Decodes a SessionViewApplied message from the specified reader or buffer.
             * @param reader Reader or buffer to decode from
             * @param [length] Message length if known beforehand
             * @returns SessionViewApplied
             * @throws {Error} If the payload is not a reader or valid buffer
             * @throws {$protobuf.util.ProtocolError} If required fields are missing
             */
            public static decode(reader: ($protobuf.Reader|Uint8Array), length?: number): muster.app.SessionViewApplied;

            /**
             * Gets the default type url for SessionViewApplied
             * @param [typeUrlPrefix] your custom typeUrlPrefix(default "type.googleapis.com")
             * @returns The default type url
             */
            public static getTypeUrl(typeUrlPrefix?: string): string;
        }

        /** Properties of a SessionLoadMarker. */
        interface ISessionLoadMarker {

            /** SessionLoadMarker traceId */
            traceId?: (string|null);

            /** SessionLoadMarker historyReady */
            historyReady?: (boolean|null);
        }

        /** Represents a SessionLoadMarker. */
        class SessionLoadMarker implements ISessionLoadMarker {

            /**
             * Constructs a new SessionLoadMarker.
             * @param [properties] Properties to set
             */
            constructor(properties?: muster.app.ISessionLoadMarker);

            /** SessionLoadMarker traceId. */
            public traceId: string;

            /** SessionLoadMarker historyReady. */
            public historyReady: boolean;

            /**
             * Creates a new SessionLoadMarker instance using the specified properties.
             * @param [properties] Properties to set
             * @returns SessionLoadMarker instance
             */
            public static create(properties?: muster.app.ISessionLoadMarker): muster.app.SessionLoadMarker;

            /**
             * Encodes the specified SessionLoadMarker message. Does not implicitly {@link muster.app.SessionLoadMarker.verify|verify} messages.
             * @param message SessionLoadMarker message or plain object to encode
             * @param [writer] Writer to encode to
             * @returns Writer
             */
            public static encode(message: muster.app.ISessionLoadMarker, writer?: $protobuf.Writer): $protobuf.Writer;

            /**
             * Decodes a SessionLoadMarker message from the specified reader or buffer.
             * @param reader Reader or buffer to decode from
             * @param [length] Message length if known beforehand
             * @returns SessionLoadMarker
             * @throws {Error} If the payload is not a reader or valid buffer
             * @throws {$protobuf.util.ProtocolError} If required fields are missing
             */
            public static decode(reader: ($protobuf.Reader|Uint8Array), length?: number): muster.app.SessionLoadMarker;

            /**
             * Gets the default type url for SessionLoadMarker
             * @param [typeUrlPrefix] your custom typeUrlPrefix(default "type.googleapis.com")
             * @returns The default type url
             */
            public static getTypeUrl(typeUrlPrefix?: string): string;
        }

        /** Properties of a DesktopUpdateAction. */
        interface IDesktopUpdateAction {

            /** DesktopUpdateAction action */
            action?: (muster.app.DesktopUpdateAction.Action|null);
        }

        /** Represents a DesktopUpdateAction. */
        class DesktopUpdateAction implements IDesktopUpdateAction {

            /**
             * Constructs a new DesktopUpdateAction.
             * @param [properties] Properties to set
             */
            constructor(properties?: muster.app.IDesktopUpdateAction);

            /** DesktopUpdateAction action. */
            public action: muster.app.DesktopUpdateAction.Action;

            /**
             * Creates a new DesktopUpdateAction instance using the specified properties.
             * @param [properties] Properties to set
             * @returns DesktopUpdateAction instance
             */
            public static create(properties?: muster.app.IDesktopUpdateAction): muster.app.DesktopUpdateAction;

            /**
             * Encodes the specified DesktopUpdateAction message. Does not implicitly {@link muster.app.DesktopUpdateAction.verify|verify} messages.
             * @param message DesktopUpdateAction message or plain object to encode
             * @param [writer] Writer to encode to
             * @returns Writer
             */
            public static encode(message: muster.app.IDesktopUpdateAction, writer?: $protobuf.Writer): $protobuf.Writer;

            /**
             * Decodes a DesktopUpdateAction message from the specified reader or buffer.
             * @param reader Reader or buffer to decode from
             * @param [length] Message length if known beforehand
             * @returns DesktopUpdateAction
             * @throws {Error} If the payload is not a reader or valid buffer
             * @throws {$protobuf.util.ProtocolError} If required fields are missing
             */
            public static decode(reader: ($protobuf.Reader|Uint8Array), length?: number): muster.app.DesktopUpdateAction;

            /**
             * Gets the default type url for DesktopUpdateAction
             * @param [typeUrlPrefix] your custom typeUrlPrefix(default "type.googleapis.com")
             * @returns The default type url
             */
            public static getTypeUrl(typeUrlPrefix?: string): string;
        }

        namespace DesktopUpdateAction {

            /** Action enum. */
            enum Action {
                CHECK = 0,
                DOWNLOAD = 1,
                INSTALL = 2,
                AUTO_ON = 3,
                AUTO_OFF = 4
            }
        }

        /** Properties of a DesktopUpdateView. */
        interface IDesktopUpdateView {

            /** DesktopUpdateView supported */
            supported?: (boolean|null);

            /** DesktopUpdateView status */
            status?: (string|null);

            /** DesktopUpdateView version */
            version?: (string|null);

            /** DesktopUpdateView error */
            error?: (string|null);

            /** DesktopUpdateView canCheck */
            canCheck?: (boolean|null);

            /** DesktopUpdateView canDownload */
            canDownload?: (boolean|null);

            /** DesktopUpdateView canInstall */
            canInstall?: (boolean|null);

            /** DesktopUpdateView automatic */
            automatic?: (boolean|null);
        }

        /** Represents a DesktopUpdateView. */
        class DesktopUpdateView implements IDesktopUpdateView {

            /**
             * Constructs a new DesktopUpdateView.
             * @param [properties] Properties to set
             */
            constructor(properties?: muster.app.IDesktopUpdateView);

            /** DesktopUpdateView supported. */
            public supported: boolean;

            /** DesktopUpdateView status. */
            public status: string;

            /** DesktopUpdateView version. */
            public version: string;

            /** DesktopUpdateView error. */
            public error: string;

            /** DesktopUpdateView canCheck. */
            public canCheck: boolean;

            /** DesktopUpdateView canDownload. */
            public canDownload: boolean;

            /** DesktopUpdateView canInstall. */
            public canInstall: boolean;

            /** DesktopUpdateView automatic. */
            public automatic: boolean;

            /**
             * Creates a new DesktopUpdateView instance using the specified properties.
             * @param [properties] Properties to set
             * @returns DesktopUpdateView instance
             */
            public static create(properties?: muster.app.IDesktopUpdateView): muster.app.DesktopUpdateView;

            /**
             * Encodes the specified DesktopUpdateView message. Does not implicitly {@link muster.app.DesktopUpdateView.verify|verify} messages.
             * @param message DesktopUpdateView message or plain object to encode
             * @param [writer] Writer to encode to
             * @returns Writer
             */
            public static encode(message: muster.app.IDesktopUpdateView, writer?: $protobuf.Writer): $protobuf.Writer;

            /**
             * Decodes a DesktopUpdateView message from the specified reader or buffer.
             * @param reader Reader or buffer to decode from
             * @param [length] Message length if known beforehand
             * @returns DesktopUpdateView
             * @throws {Error} If the payload is not a reader or valid buffer
             * @throws {$protobuf.util.ProtocolError} If required fields are missing
             */
            public static decode(reader: ($protobuf.Reader|Uint8Array), length?: number): muster.app.DesktopUpdateView;

            /**
             * Gets the default type url for DesktopUpdateView
             * @param [typeUrlPrefix] your custom typeUrlPrefix(default "type.googleapis.com")
             * @returns The default type url
             */
            public static getTypeUrl(typeUrlPrefix?: string): string;
        }

        /** Properties of a DesktopSetupAction. */
        interface IDesktopSetupAction {

            /** DesktopSetupAction action */
            action?: (muster.app.DesktopSetupAction.Action|null);
        }

        /** Represents a DesktopSetupAction. */
        class DesktopSetupAction implements IDesktopSetupAction {

            /**
             * Constructs a new DesktopSetupAction.
             * @param [properties] Properties to set
             */
            constructor(properties?: muster.app.IDesktopSetupAction);

            /** DesktopSetupAction action. */
            public action: muster.app.DesktopSetupAction.Action;

            /**
             * Creates a new DesktopSetupAction instance using the specified properties.
             * @param [properties] Properties to set
             * @returns DesktopSetupAction instance
             */
            public static create(properties?: muster.app.IDesktopSetupAction): muster.app.DesktopSetupAction;

            /**
             * Encodes the specified DesktopSetupAction message. Does not implicitly {@link muster.app.DesktopSetupAction.verify|verify} messages.
             * @param message DesktopSetupAction message or plain object to encode
             * @param [writer] Writer to encode to
             * @returns Writer
             */
            public static encode(message: muster.app.IDesktopSetupAction, writer?: $protobuf.Writer): $protobuf.Writer;

            /**
             * Decodes a DesktopSetupAction message from the specified reader or buffer.
             * @param reader Reader or buffer to decode from
             * @param [length] Message length if known beforehand
             * @returns DesktopSetupAction
             * @throws {Error} If the payload is not a reader or valid buffer
             * @throws {$protobuf.util.ProtocolError} If required fields are missing
             */
            public static decode(reader: ($protobuf.Reader|Uint8Array), length?: number): muster.app.DesktopSetupAction;

            /**
             * Gets the default type url for DesktopSetupAction
             * @param [typeUrlPrefix] your custom typeUrlPrefix(default "type.googleapis.com")
             * @returns The default type url
             */
            public static getTypeUrl(typeUrlPrefix?: string): string;
        }

        namespace DesktopSetupAction {

            /** Action enum. */
            enum Action {
                SHOW = 0,
                DISMISS = 1,
                INSTALL = 2,
                CHECK = 4,
                RESTART = 5,
                RETRY_VNET = 6
            }
        }

        /** Properties of a SetDeviceLockedUse. */
        interface ISetDeviceLockedUse {

            /** SetDeviceLockedUse deviceId */
            deviceId?: (string|null);

            /** SetDeviceLockedUse on */
            on?: (boolean|null);
        }

        /** Represents a SetDeviceLockedUse. */
        class SetDeviceLockedUse implements ISetDeviceLockedUse {

            /**
             * Constructs a new SetDeviceLockedUse.
             * @param [properties] Properties to set
             */
            constructor(properties?: muster.app.ISetDeviceLockedUse);

            /** SetDeviceLockedUse deviceId. */
            public deviceId: string;

            /** SetDeviceLockedUse on. */
            public on: boolean;

            /**
             * Creates a new SetDeviceLockedUse instance using the specified properties.
             * @param [properties] Properties to set
             * @returns SetDeviceLockedUse instance
             */
            public static create(properties?: muster.app.ISetDeviceLockedUse): muster.app.SetDeviceLockedUse;

            /**
             * Encodes the specified SetDeviceLockedUse message. Does not implicitly {@link muster.app.SetDeviceLockedUse.verify|verify} messages.
             * @param message SetDeviceLockedUse message or plain object to encode
             * @param [writer] Writer to encode to
             * @returns Writer
             */
            public static encode(message: muster.app.ISetDeviceLockedUse, writer?: $protobuf.Writer): $protobuf.Writer;

            /**
             * Decodes a SetDeviceLockedUse message from the specified reader or buffer.
             * @param reader Reader or buffer to decode from
             * @param [length] Message length if known beforehand
             * @returns SetDeviceLockedUse
             * @throws {Error} If the payload is not a reader or valid buffer
             * @throws {$protobuf.util.ProtocolError} If required fields are missing
             */
            public static decode(reader: ($protobuf.Reader|Uint8Array), length?: number): muster.app.SetDeviceLockedUse;

            /**
             * Gets the default type url for SetDeviceLockedUse
             * @param [typeUrlPrefix] your custom typeUrlPrefix(default "type.googleapis.com")
             * @returns The default type url
             */
            public static getTypeUrl(typeUrlPrefix?: string): string;
        }

        /** Properties of a DeviceLockedUseView. */
        interface IDeviceLockedUseView {

            /** DeviceLockedUseView deviceId */
            deviceId?: (string|null);

            /** DeviceLockedUseView on */
            on?: (boolean|null);

            /** DeviceLockedUseView enabled */
            enabled?: (boolean|null);

            /** DeviceLockedUseView busy */
            busy?: (boolean|null);

            /** DeviceLockedUseView status */
            status?: (string|null);
        }

        /** Represents a DeviceLockedUseView. */
        class DeviceLockedUseView implements IDeviceLockedUseView {

            /**
             * Constructs a new DeviceLockedUseView.
             * @param [properties] Properties to set
             */
            constructor(properties?: muster.app.IDeviceLockedUseView);

            /** DeviceLockedUseView deviceId. */
            public deviceId: string;

            /** DeviceLockedUseView on. */
            public on: boolean;

            /** DeviceLockedUseView enabled. */
            public enabled: boolean;

            /** DeviceLockedUseView busy. */
            public busy: boolean;

            /** DeviceLockedUseView status. */
            public status: string;

            /**
             * Creates a new DeviceLockedUseView instance using the specified properties.
             * @param [properties] Properties to set
             * @returns DeviceLockedUseView instance
             */
            public static create(properties?: muster.app.IDeviceLockedUseView): muster.app.DeviceLockedUseView;

            /**
             * Encodes the specified DeviceLockedUseView message. Does not implicitly {@link muster.app.DeviceLockedUseView.verify|verify} messages.
             * @param message DeviceLockedUseView message or plain object to encode
             * @param [writer] Writer to encode to
             * @returns Writer
             */
            public static encode(message: muster.app.IDeviceLockedUseView, writer?: $protobuf.Writer): $protobuf.Writer;

            /**
             * Decodes a DeviceLockedUseView message from the specified reader or buffer.
             * @param reader Reader or buffer to decode from
             * @param [length] Message length if known beforehand
             * @returns DeviceLockedUseView
             * @throws {Error} If the payload is not a reader or valid buffer
             * @throws {$protobuf.util.ProtocolError} If required fields are missing
             */
            public static decode(reader: ($protobuf.Reader|Uint8Array), length?: number): muster.app.DeviceLockedUseView;

            /**
             * Gets the default type url for DeviceLockedUseView
             * @param [typeUrlPrefix] your custom typeUrlPrefix(default "type.googleapis.com")
             * @returns The default type url
             */
            public static getTypeUrl(typeUrlPrefix?: string): string;
        }

        /** Properties of a DeviceBlackoutView. */
        interface IDeviceBlackoutView {

            /** DeviceBlackoutView deviceId */
            deviceId?: (string|null);

            /** DeviceBlackoutView on */
            on?: (boolean|null);

            /** DeviceBlackoutView enabled */
            enabled?: (boolean|null);

            /** DeviceBlackoutView busy */
            busy?: (boolean|null);

            /** DeviceBlackoutView status */
            status?: (string|null);
        }

        /** Represents a DeviceBlackoutView. */
        class DeviceBlackoutView implements IDeviceBlackoutView {

            /**
             * Constructs a new DeviceBlackoutView.
             * @param [properties] Properties to set
             */
            constructor(properties?: muster.app.IDeviceBlackoutView);

            /** DeviceBlackoutView deviceId. */
            public deviceId: string;

            /** DeviceBlackoutView on. */
            public on: boolean;

            /** DeviceBlackoutView enabled. */
            public enabled: boolean;

            /** DeviceBlackoutView busy. */
            public busy: boolean;

            /** DeviceBlackoutView status. */
            public status: string;

            /**
             * Creates a new DeviceBlackoutView instance using the specified properties.
             * @param [properties] Properties to set
             * @returns DeviceBlackoutView instance
             */
            public static create(properties?: muster.app.IDeviceBlackoutView): muster.app.DeviceBlackoutView;

            /**
             * Encodes the specified DeviceBlackoutView message. Does not implicitly {@link muster.app.DeviceBlackoutView.verify|verify} messages.
             * @param message DeviceBlackoutView message or plain object to encode
             * @param [writer] Writer to encode to
             * @returns Writer
             */
            public static encode(message: muster.app.IDeviceBlackoutView, writer?: $protobuf.Writer): $protobuf.Writer;

            /**
             * Decodes a DeviceBlackoutView message from the specified reader or buffer.
             * @param reader Reader or buffer to decode from
             * @param [length] Message length if known beforehand
             * @returns DeviceBlackoutView
             * @throws {Error} If the payload is not a reader or valid buffer
             * @throws {$protobuf.util.ProtocolError} If required fields are missing
             */
            public static decode(reader: ($protobuf.Reader|Uint8Array), length?: number): muster.app.DeviceBlackoutView;

            /**
             * Gets the default type url for DeviceBlackoutView
             * @param [typeUrlPrefix] your custom typeUrlPrefix(default "type.googleapis.com")
             * @returns The default type url
             */
            public static getTypeUrl(typeUrlPrefix?: string): string;
        }

        /** Properties of a CancelLockedUse. */
        interface ICancelLockedUse {
        }

        /** Represents a CancelLockedUse. */
        class CancelLockedUse implements ICancelLockedUse {

            /**
             * Constructs a new CancelLockedUse.
             * @param [properties] Properties to set
             */
            constructor(properties?: muster.app.ICancelLockedUse);

            /**
             * Creates a new CancelLockedUse instance using the specified properties.
             * @param [properties] Properties to set
             * @returns CancelLockedUse instance
             */
            public static create(properties?: muster.app.ICancelLockedUse): muster.app.CancelLockedUse;

            /**
             * Encodes the specified CancelLockedUse message. Does not implicitly {@link muster.app.CancelLockedUse.verify|verify} messages.
             * @param message CancelLockedUse message or plain object to encode
             * @param [writer] Writer to encode to
             * @returns Writer
             */
            public static encode(message: muster.app.ICancelLockedUse, writer?: $protobuf.Writer): $protobuf.Writer;

            /**
             * Decodes a CancelLockedUse message from the specified reader or buffer.
             * @param reader Reader or buffer to decode from
             * @param [length] Message length if known beforehand
             * @returns CancelLockedUse
             * @throws {Error} If the payload is not a reader or valid buffer
             * @throws {$protobuf.util.ProtocolError} If required fields are missing
             */
            public static decode(reader: ($protobuf.Reader|Uint8Array), length?: number): muster.app.CancelLockedUse;

            /**
             * Gets the default type url for CancelLockedUse
             * @param [typeUrlPrefix] your custom typeUrlPrefix(default "type.googleapis.com")
             * @returns The default type url
             */
            public static getTypeUrl(typeUrlPrefix?: string): string;
        }

        /** Properties of a Refresh. */
        interface IRefresh {
        }

        /** Represents a Refresh. */
        class Refresh implements IRefresh {

            /**
             * Constructs a new Refresh.
             * @param [properties] Properties to set
             */
            constructor(properties?: muster.app.IRefresh);

            /**
             * Creates a new Refresh instance using the specified properties.
             * @param [properties] Properties to set
             * @returns Refresh instance
             */
            public static create(properties?: muster.app.IRefresh): muster.app.Refresh;

            /**
             * Encodes the specified Refresh message. Does not implicitly {@link muster.app.Refresh.verify|verify} messages.
             * @param message Refresh message or plain object to encode
             * @param [writer] Writer to encode to
             * @returns Writer
             */
            public static encode(message: muster.app.IRefresh, writer?: $protobuf.Writer): $protobuf.Writer;

            /**
             * Decodes a Refresh message from the specified reader or buffer.
             * @param reader Reader or buffer to decode from
             * @param [length] Message length if known beforehand
             * @returns Refresh
             * @throws {Error} If the payload is not a reader or valid buffer
             * @throws {$protobuf.util.ProtocolError} If required fields are missing
             */
            public static decode(reader: ($protobuf.Reader|Uint8Array), length?: number): muster.app.Refresh;

            /**
             * Gets the default type url for Refresh
             * @param [typeUrlPrefix] your custom typeUrlPrefix(default "type.googleapis.com")
             * @returns The default type url
             */
            public static getTypeUrl(typeUrlPrefix?: string): string;
        }

        /** Properties of a Navigate. */
        interface INavigate {

            /** Navigate screen */
            screen?: (muster.app.Screen|null);

            /** Navigate back */
            back?: (boolean|null);

            /** Navigate backCount */
            backCount?: (number|null);

            /** Navigate expectedPath */
            expectedPath?: (muster.app.Screen[]|null);
        }

        /** Represents a Navigate. */
        class Navigate implements INavigate {

            /**
             * Constructs a new Navigate.
             * @param [properties] Properties to set
             */
            constructor(properties?: muster.app.INavigate);

            /** Navigate screen. */
            public screen: muster.app.Screen;

            /** Navigate back. */
            public back: boolean;

            /** Navigate backCount. */
            public backCount: number;

            /** Navigate expectedPath. */
            public expectedPath: muster.app.Screen[];

            /**
             * Creates a new Navigate instance using the specified properties.
             * @param [properties] Properties to set
             * @returns Navigate instance
             */
            public static create(properties?: muster.app.INavigate): muster.app.Navigate;

            /**
             * Encodes the specified Navigate message. Does not implicitly {@link muster.app.Navigate.verify|verify} messages.
             * @param message Navigate message or plain object to encode
             * @param [writer] Writer to encode to
             * @returns Writer
             */
            public static encode(message: muster.app.INavigate, writer?: $protobuf.Writer): $protobuf.Writer;

            /**
             * Decodes a Navigate message from the specified reader or buffer.
             * @param reader Reader or buffer to decode from
             * @param [length] Message length if known beforehand
             * @returns Navigate
             * @throws {Error} If the payload is not a reader or valid buffer
             * @throws {$protobuf.util.ProtocolError} If required fields are missing
             */
            public static decode(reader: ($protobuf.Reader|Uint8Array), length?: number): muster.app.Navigate;

            /**
             * Gets the default type url for Navigate
             * @param [typeUrlPrefix] your custom typeUrlPrefix(default "type.googleapis.com")
             * @returns The default type url
             */
            public static getTypeUrl(typeUrlPrefix?: string): string;
        }

        /** Properties of a Dismiss. */
        interface IDismiss {

            /** Dismiss toastId */
            toastId?: (string|null);
        }

        /** Represents a Dismiss. */
        class Dismiss implements IDismiss {

            /**
             * Constructs a new Dismiss.
             * @param [properties] Properties to set
             */
            constructor(properties?: muster.app.IDismiss);

            /** Dismiss toastId. */
            public toastId: string;

            /**
             * Creates a new Dismiss instance using the specified properties.
             * @param [properties] Properties to set
             * @returns Dismiss instance
             */
            public static create(properties?: muster.app.IDismiss): muster.app.Dismiss;

            /**
             * Encodes the specified Dismiss message. Does not implicitly {@link muster.app.Dismiss.verify|verify} messages.
             * @param message Dismiss message or plain object to encode
             * @param [writer] Writer to encode to
             * @returns Writer
             */
            public static encode(message: muster.app.IDismiss, writer?: $protobuf.Writer): $protobuf.Writer;

            /**
             * Decodes a Dismiss message from the specified reader or buffer.
             * @param reader Reader or buffer to decode from
             * @param [length] Message length if known beforehand
             * @returns Dismiss
             * @throws {Error} If the payload is not a reader or valid buffer
             * @throws {$protobuf.util.ProtocolError} If required fields are missing
             */
            public static decode(reader: ($protobuf.Reader|Uint8Array), length?: number): muster.app.Dismiss;

            /**
             * Gets the default type url for Dismiss
             * @param [typeUrlPrefix] your custom typeUrlPrefix(default "type.googleapis.com")
             * @returns The default type url
             */
            public static getTypeUrl(typeUrlPrefix?: string): string;
        }

        /** Properties of a CreateNetwork. */
        interface ICreateNetwork {

            /** CreateNetwork name */
            name?: (string|null);

            /** CreateNetwork vnetCidr */
            vnetCidr?: (string|null);
        }

        /** Represents a CreateNetwork. */
        class CreateNetwork implements ICreateNetwork {

            /**
             * Constructs a new CreateNetwork.
             * @param [properties] Properties to set
             */
            constructor(properties?: muster.app.ICreateNetwork);

            /** CreateNetwork name. */
            public name: string;

            /** CreateNetwork vnetCidr. */
            public vnetCidr: string;

            /**
             * Creates a new CreateNetwork instance using the specified properties.
             * @param [properties] Properties to set
             * @returns CreateNetwork instance
             */
            public static create(properties?: muster.app.ICreateNetwork): muster.app.CreateNetwork;

            /**
             * Encodes the specified CreateNetwork message. Does not implicitly {@link muster.app.CreateNetwork.verify|verify} messages.
             * @param message CreateNetwork message or plain object to encode
             * @param [writer] Writer to encode to
             * @returns Writer
             */
            public static encode(message: muster.app.ICreateNetwork, writer?: $protobuf.Writer): $protobuf.Writer;

            /**
             * Decodes a CreateNetwork message from the specified reader or buffer.
             * @param reader Reader or buffer to decode from
             * @param [length] Message length if known beforehand
             * @returns CreateNetwork
             * @throws {Error} If the payload is not a reader or valid buffer
             * @throws {$protobuf.util.ProtocolError} If required fields are missing
             */
            public static decode(reader: ($protobuf.Reader|Uint8Array), length?: number): muster.app.CreateNetwork;

            /**
             * Gets the default type url for CreateNetwork
             * @param [typeUrlPrefix] your custom typeUrlPrefix(default "type.googleapis.com")
             * @returns The default type url
             */
            public static getTypeUrl(typeUrlPrefix?: string): string;
        }

        /** Properties of a ShowInvite. */
        interface IShowInvite {

            /** ShowInvite ttlSecs */
            ttlSecs?: (number|null);
        }

        /** Represents a ShowInvite. */
        class ShowInvite implements IShowInvite {

            /**
             * Constructs a new ShowInvite.
             * @param [properties] Properties to set
             */
            constructor(properties?: muster.app.IShowInvite);

            /** ShowInvite ttlSecs. */
            public ttlSecs: number;

            /**
             * Creates a new ShowInvite instance using the specified properties.
             * @param [properties] Properties to set
             * @returns ShowInvite instance
             */
            public static create(properties?: muster.app.IShowInvite): muster.app.ShowInvite;

            /**
             * Encodes the specified ShowInvite message. Does not implicitly {@link muster.app.ShowInvite.verify|verify} messages.
             * @param message ShowInvite message or plain object to encode
             * @param [writer] Writer to encode to
             * @returns Writer
             */
            public static encode(message: muster.app.IShowInvite, writer?: $protobuf.Writer): $protobuf.Writer;

            /**
             * Decodes a ShowInvite message from the specified reader or buffer.
             * @param reader Reader or buffer to decode from
             * @param [length] Message length if known beforehand
             * @returns ShowInvite
             * @throws {Error} If the payload is not a reader or valid buffer
             * @throws {$protobuf.util.ProtocolError} If required fields are missing
             */
            public static decode(reader: ($protobuf.Reader|Uint8Array), length?: number): muster.app.ShowInvite;

            /**
             * Gets the default type url for ShowInvite
             * @param [typeUrlPrefix] your custom typeUrlPrefix(default "type.googleapis.com")
             * @returns The default type url
             */
            public static getTypeUrl(typeUrlPrefix?: string): string;
        }

        /** Properties of a JoinNetwork. */
        interface IJoinNetwork {

            /** JoinNetwork inviteText */
            inviteText?: (string|null);

            /** JoinNetwork deviceName */
            deviceName?: (string|null);

            /** JoinNetwork deviceKind */
            deviceKind?: (string|null);
        }

        /** Represents a JoinNetwork. */
        class JoinNetwork implements IJoinNetwork {

            /**
             * Constructs a new JoinNetwork.
             * @param [properties] Properties to set
             */
            constructor(properties?: muster.app.IJoinNetwork);

            /** JoinNetwork inviteText. */
            public inviteText: string;

            /** JoinNetwork deviceName. */
            public deviceName: string;

            /** JoinNetwork deviceKind. */
            public deviceKind: string;

            /**
             * Creates a new JoinNetwork instance using the specified properties.
             * @param [properties] Properties to set
             * @returns JoinNetwork instance
             */
            public static create(properties?: muster.app.IJoinNetwork): muster.app.JoinNetwork;

            /**
             * Encodes the specified JoinNetwork message. Does not implicitly {@link muster.app.JoinNetwork.verify|verify} messages.
             * @param message JoinNetwork message or plain object to encode
             * @param [writer] Writer to encode to
             * @returns Writer
             */
            public static encode(message: muster.app.IJoinNetwork, writer?: $protobuf.Writer): $protobuf.Writer;

            /**
             * Decodes a JoinNetwork message from the specified reader or buffer.
             * @param reader Reader or buffer to decode from
             * @param [length] Message length if known beforehand
             * @returns JoinNetwork
             * @throws {Error} If the payload is not a reader or valid buffer
             * @throws {$protobuf.util.ProtocolError} If required fields are missing
             */
            public static decode(reader: ($protobuf.Reader|Uint8Array), length?: number): muster.app.JoinNetwork;

            /**
             * Gets the default type url for JoinNetwork
             * @param [typeUrlPrefix] your custom typeUrlPrefix(default "type.googleapis.com")
             * @returns The default type url
             */
            public static getTypeUrl(typeUrlPrefix?: string): string;
        }

        /** Properties of a DecideJoin. */
        interface IDecideJoin {

            /** DecideJoin deviceId */
            deviceId?: (string|null);

            /** DecideJoin approve */
            approve?: (boolean|null);

            /** DecideJoin scopes */
            scopes?: (string[]|null);

            /** DecideJoin reason */
            reason?: (string|null);
        }

        /** Represents a DecideJoin. */
        class DecideJoin implements IDecideJoin {

            /**
             * Constructs a new DecideJoin.
             * @param [properties] Properties to set
             */
            constructor(properties?: muster.app.IDecideJoin);

            /** DecideJoin deviceId. */
            public deviceId: string;

            /** DecideJoin approve. */
            public approve: boolean;

            /** DecideJoin scopes. */
            public scopes: string[];

            /** DecideJoin reason. */
            public reason: string;

            /**
             * Creates a new DecideJoin instance using the specified properties.
             * @param [properties] Properties to set
             * @returns DecideJoin instance
             */
            public static create(properties?: muster.app.IDecideJoin): muster.app.DecideJoin;

            /**
             * Encodes the specified DecideJoin message. Does not implicitly {@link muster.app.DecideJoin.verify|verify} messages.
             * @param message DecideJoin message or plain object to encode
             * @param [writer] Writer to encode to
             * @returns Writer
             */
            public static encode(message: muster.app.IDecideJoin, writer?: $protobuf.Writer): $protobuf.Writer;

            /**
             * Decodes a DecideJoin message from the specified reader or buffer.
             * @param reader Reader or buffer to decode from
             * @param [length] Message length if known beforehand
             * @returns DecideJoin
             * @throws {Error} If the payload is not a reader or valid buffer
             * @throws {$protobuf.util.ProtocolError} If required fields are missing
             */
            public static decode(reader: ($protobuf.Reader|Uint8Array), length?: number): muster.app.DecideJoin;

            /**
             * Gets the default type url for DecideJoin
             * @param [typeUrlPrefix] your custom typeUrlPrefix(default "type.googleapis.com")
             * @returns The default type url
             */
            public static getTypeUrl(typeUrlPrefix?: string): string;
        }

        /** Properties of a RemoveDevice. */
        interface IRemoveDevice {

            /** RemoveDevice deviceId */
            deviceId?: (string|null);
        }

        /** Represents a RemoveDevice. */
        class RemoveDevice implements IRemoveDevice {

            /**
             * Constructs a new RemoveDevice.
             * @param [properties] Properties to set
             */
            constructor(properties?: muster.app.IRemoveDevice);

            /** RemoveDevice deviceId. */
            public deviceId: string;

            /**
             * Creates a new RemoveDevice instance using the specified properties.
             * @param [properties] Properties to set
             * @returns RemoveDevice instance
             */
            public static create(properties?: muster.app.IRemoveDevice): muster.app.RemoveDevice;

            /**
             * Encodes the specified RemoveDevice message. Does not implicitly {@link muster.app.RemoveDevice.verify|verify} messages.
             * @param message RemoveDevice message or plain object to encode
             * @param [writer] Writer to encode to
             * @returns Writer
             */
            public static encode(message: muster.app.IRemoveDevice, writer?: $protobuf.Writer): $protobuf.Writer;

            /**
             * Decodes a RemoveDevice message from the specified reader or buffer.
             * @param reader Reader or buffer to decode from
             * @param [length] Message length if known beforehand
             * @returns RemoveDevice
             * @throws {Error} If the payload is not a reader or valid buffer
             * @throws {$protobuf.util.ProtocolError} If required fields are missing
             */
            public static decode(reader: ($protobuf.Reader|Uint8Array), length?: number): muster.app.RemoveDevice;

            /**
             * Gets the default type url for RemoveDevice
             * @param [typeUrlPrefix] your custom typeUrlPrefix(default "type.googleapis.com")
             * @returns The default type url
             */
            public static getTypeUrl(typeUrlPrefix?: string): string;
        }

        /** Properties of a SetScopes. */
        interface ISetScopes {

            /** SetScopes clearSavedPortRules */
            clearSavedPortRules?: (boolean|null);

            /** SetScopes deviceId */
            deviceId?: (string|null);

            /** SetScopes scopes */
            scopes?: (string[]|null);

            /** SetScopes role */
            role?: (string|null);
        }

        /** Represents a SetScopes. */
        class SetScopes implements ISetScopes {

            /**
             * Constructs a new SetScopes.
             * @param [properties] Properties to set
             */
            constructor(properties?: muster.app.ISetScopes);

            /** SetScopes clearSavedPortRules. */
            public clearSavedPortRules: boolean;

            /** SetScopes deviceId. */
            public deviceId: string;

            /** SetScopes scopes. */
            public scopes: string[];

            /** SetScopes role. */
            public role: string;

            /**
             * Creates a new SetScopes instance using the specified properties.
             * @param [properties] Properties to set
             * @returns SetScopes instance
             */
            public static create(properties?: muster.app.ISetScopes): muster.app.SetScopes;

            /**
             * Encodes the specified SetScopes message. Does not implicitly {@link muster.app.SetScopes.verify|verify} messages.
             * @param message SetScopes message or plain object to encode
             * @param [writer] Writer to encode to
             * @returns Writer
             */
            public static encode(message: muster.app.ISetScopes, writer?: $protobuf.Writer): $protobuf.Writer;

            /**
             * Decodes a SetScopes message from the specified reader or buffer.
             * @param reader Reader or buffer to decode from
             * @param [length] Message length if known beforehand
             * @returns SetScopes
             * @throws {Error} If the payload is not a reader or valid buffer
             * @throws {$protobuf.util.ProtocolError} If required fields are missing
             */
            public static decode(reader: ($protobuf.Reader|Uint8Array), length?: number): muster.app.SetScopes;

            /**
             * Gets the default type url for SetScopes
             * @param [typeUrlPrefix] your custom typeUrlPrefix(default "type.googleapis.com")
             * @returns The default type url
             */
            public static getTypeUrl(typeUrlPrefix?: string): string;
        }

        /** Properties of a SetRelay. */
        interface ISetRelay {

            /** SetRelay relay */
            relay?: (string|null);
        }

        /** Represents a SetRelay. */
        class SetRelay implements ISetRelay {

            /**
             * Constructs a new SetRelay.
             * @param [properties] Properties to set
             */
            constructor(properties?: muster.app.ISetRelay);

            /** SetRelay relay. */
            public relay: string;

            /**
             * Creates a new SetRelay instance using the specified properties.
             * @param [properties] Properties to set
             * @returns SetRelay instance
             */
            public static create(properties?: muster.app.ISetRelay): muster.app.SetRelay;

            /**
             * Encodes the specified SetRelay message. Does not implicitly {@link muster.app.SetRelay.verify|verify} messages.
             * @param message SetRelay message or plain object to encode
             * @param [writer] Writer to encode to
             * @returns Writer
             */
            public static encode(message: muster.app.ISetRelay, writer?: $protobuf.Writer): $protobuf.Writer;

            /**
             * Decodes a SetRelay message from the specified reader or buffer.
             * @param reader Reader or buffer to decode from
             * @param [length] Message length if known beforehand
             * @returns SetRelay
             * @throws {Error} If the payload is not a reader or valid buffer
             * @throws {$protobuf.util.ProtocolError} If required fields are missing
             */
            public static decode(reader: ($protobuf.Reader|Uint8Array), length?: number): muster.app.SetRelay;

            /**
             * Gets the default type url for SetRelay
             * @param [typeUrlPrefix] your custom typeUrlPrefix(default "type.googleapis.com")
             * @returns The default type url
             */
            public static getTypeUrl(typeUrlPrefix?: string): string;
        }

        /** Properties of a RequestAccessibility. */
        interface IRequestAccessibility {
        }

        /** Represents a RequestAccessibility. */
        class RequestAccessibility implements IRequestAccessibility {

            /**
             * Constructs a new RequestAccessibility.
             * @param [properties] Properties to set
             */
            constructor(properties?: muster.app.IRequestAccessibility);

            /**
             * Creates a new RequestAccessibility instance using the specified properties.
             * @param [properties] Properties to set
             * @returns RequestAccessibility instance
             */
            public static create(properties?: muster.app.IRequestAccessibility): muster.app.RequestAccessibility;

            /**
             * Encodes the specified RequestAccessibility message. Does not implicitly {@link muster.app.RequestAccessibility.verify|verify} messages.
             * @param message RequestAccessibility message or plain object to encode
             * @param [writer] Writer to encode to
             * @returns Writer
             */
            public static encode(message: muster.app.IRequestAccessibility, writer?: $protobuf.Writer): $protobuf.Writer;

            /**
             * Decodes a RequestAccessibility message from the specified reader or buffer.
             * @param reader Reader or buffer to decode from
             * @param [length] Message length if known beforehand
             * @returns RequestAccessibility
             * @throws {Error} If the payload is not a reader or valid buffer
             * @throws {$protobuf.util.ProtocolError} If required fields are missing
             */
            public static decode(reader: ($protobuf.Reader|Uint8Array), length?: number): muster.app.RequestAccessibility;

            /**
             * Gets the default type url for RequestAccessibility
             * @param [typeUrlPrefix] your custom typeUrlPrefix(default "type.googleapis.com")
             * @returns The default type url
             */
            public static getTypeUrl(typeUrlPrefix?: string): string;
        }

        /** Properties of a RequestScreenRecording. */
        interface IRequestScreenRecording {
        }

        /** Represents a RequestScreenRecording. */
        class RequestScreenRecording implements IRequestScreenRecording {

            /**
             * Constructs a new RequestScreenRecording.
             * @param [properties] Properties to set
             */
            constructor(properties?: muster.app.IRequestScreenRecording);

            /**
             * Creates a new RequestScreenRecording instance using the specified properties.
             * @param [properties] Properties to set
             * @returns RequestScreenRecording instance
             */
            public static create(properties?: muster.app.IRequestScreenRecording): muster.app.RequestScreenRecording;

            /**
             * Encodes the specified RequestScreenRecording message. Does not implicitly {@link muster.app.RequestScreenRecording.verify|verify} messages.
             * @param message RequestScreenRecording message or plain object to encode
             * @param [writer] Writer to encode to
             * @returns Writer
             */
            public static encode(message: muster.app.IRequestScreenRecording, writer?: $protobuf.Writer): $protobuf.Writer;

            /**
             * Decodes a RequestScreenRecording message from the specified reader or buffer.
             * @param reader Reader or buffer to decode from
             * @param [length] Message length if known beforehand
             * @returns RequestScreenRecording
             * @throws {Error} If the payload is not a reader or valid buffer
             * @throws {$protobuf.util.ProtocolError} If required fields are missing
             */
            public static decode(reader: ($protobuf.Reader|Uint8Array), length?: number): muster.app.RequestScreenRecording;

            /**
             * Gets the default type url for RequestScreenRecording
             * @param [typeUrlPrefix] your custom typeUrlPrefix(default "type.googleapis.com")
             * @returns The default type url
             */
            public static getTypeUrl(typeUrlPrefix?: string): string;
        }

        /** Properties of a RequestTerminalAuthorization. */
        interface IRequestTerminalAuthorization {
        }

        /** Represents a RequestTerminalAuthorization. */
        class RequestTerminalAuthorization implements IRequestTerminalAuthorization {

            /**
             * Constructs a new RequestTerminalAuthorization.
             * @param [properties] Properties to set
             */
            constructor(properties?: muster.app.IRequestTerminalAuthorization);

            /**
             * Creates a new RequestTerminalAuthorization instance using the specified properties.
             * @param [properties] Properties to set
             * @returns RequestTerminalAuthorization instance
             */
            public static create(properties?: muster.app.IRequestTerminalAuthorization): muster.app.RequestTerminalAuthorization;

            /**
             * Encodes the specified RequestTerminalAuthorization message. Does not implicitly {@link muster.app.RequestTerminalAuthorization.verify|verify} messages.
             * @param message RequestTerminalAuthorization message or plain object to encode
             * @param [writer] Writer to encode to
             * @returns Writer
             */
            public static encode(message: muster.app.IRequestTerminalAuthorization, writer?: $protobuf.Writer): $protobuf.Writer;

            /**
             * Decodes a RequestTerminalAuthorization message from the specified reader or buffer.
             * @param reader Reader or buffer to decode from
             * @param [length] Message length if known beforehand
             * @returns RequestTerminalAuthorization
             * @throws {Error} If the payload is not a reader or valid buffer
             * @throws {$protobuf.util.ProtocolError} If required fields are missing
             */
            public static decode(reader: ($protobuf.Reader|Uint8Array), length?: number): muster.app.RequestTerminalAuthorization;

            /**
             * Gets the default type url for RequestTerminalAuthorization
             * @param [typeUrlPrefix] your custom typeUrlPrefix(default "type.googleapis.com")
             * @returns The default type url
             */
            public static getTypeUrl(typeUrlPrefix?: string): string;
        }

        /** Properties of a SetCover. */
        interface ISetCover {

            /** SetCover on */
            on?: (boolean|null);

            /** SetCover deviceId */
            deviceId?: (string|null);
        }

        /** Represents a SetCover. */
        class SetCover implements ISetCover {

            /**
             * Constructs a new SetCover.
             * @param [properties] Properties to set
             */
            constructor(properties?: muster.app.ISetCover);

            /** SetCover on. */
            public on: boolean;

            /** SetCover deviceId. */
            public deviceId: string;

            /**
             * Creates a new SetCover instance using the specified properties.
             * @param [properties] Properties to set
             * @returns SetCover instance
             */
            public static create(properties?: muster.app.ISetCover): muster.app.SetCover;

            /**
             * Encodes the specified SetCover message. Does not implicitly {@link muster.app.SetCover.verify|verify} messages.
             * @param message SetCover message or plain object to encode
             * @param [writer] Writer to encode to
             * @returns Writer
             */
            public static encode(message: muster.app.ISetCover, writer?: $protobuf.Writer): $protobuf.Writer;

            /**
             * Decodes a SetCover message from the specified reader or buffer.
             * @param reader Reader or buffer to decode from
             * @param [length] Message length if known beforehand
             * @returns SetCover
             * @throws {Error} If the payload is not a reader or valid buffer
             * @throws {$protobuf.util.ProtocolError} If required fields are missing
             */
            public static decode(reader: ($protobuf.Reader|Uint8Array), length?: number): muster.app.SetCover;

            /**
             * Gets the default type url for SetCover
             * @param [typeUrlPrefix] your custom typeUrlPrefix(default "type.googleapis.com")
             * @returns The default type url
             */
            public static getTypeUrl(typeUrlPrefix?: string): string;
        }

        /** Properties of an EditApplicationAccess. */
        interface IEditApplicationAccess {

            /** EditApplicationAccess bundleId */
            bundleId?: (string|null);

            /** EditApplicationAccess enabled */
            enabled?: (boolean|null);
        }

        /** Represents an EditApplicationAccess. */
        class EditApplicationAccess implements IEditApplicationAccess {

            /**
             * Constructs a new EditApplicationAccess.
             * @param [properties] Properties to set
             */
            constructor(properties?: muster.app.IEditApplicationAccess);

            /** EditApplicationAccess bundleId. */
            public bundleId: string;

            /** EditApplicationAccess enabled. */
            public enabled: boolean;

            /**
             * Creates a new EditApplicationAccess instance using the specified properties.
             * @param [properties] Properties to set
             * @returns EditApplicationAccess instance
             */
            public static create(properties?: muster.app.IEditApplicationAccess): muster.app.EditApplicationAccess;

            /**
             * Encodes the specified EditApplicationAccess message. Does not implicitly {@link muster.app.EditApplicationAccess.verify|verify} messages.
             * @param message EditApplicationAccess message or plain object to encode
             * @param [writer] Writer to encode to
             * @returns Writer
             */
            public static encode(message: muster.app.IEditApplicationAccess, writer?: $protobuf.Writer): $protobuf.Writer;

            /**
             * Decodes an EditApplicationAccess message from the specified reader or buffer.
             * @param reader Reader or buffer to decode from
             * @param [length] Message length if known beforehand
             * @returns EditApplicationAccess
             * @throws {Error} If the payload is not a reader or valid buffer
             * @throws {$protobuf.util.ProtocolError} If required fields are missing
             */
            public static decode(reader: ($protobuf.Reader|Uint8Array), length?: number): muster.app.EditApplicationAccess;

            /**
             * Gets the default type url for EditApplicationAccess
             * @param [typeUrlPrefix] your custom typeUrlPrefix(default "type.googleapis.com")
             * @returns The default type url
             */
            public static getTypeUrl(typeUrlPrefix?: string): string;
        }

        /** Properties of an ApplicationAccessView. */
        interface IApplicationAccessView {

            /** ApplicationAccessView bundles */
            bundles?: (string[]|null);

            /** ApplicationAccessView orcaBundleId */
            orcaBundleId?: (string|null);

            /** ApplicationAccessView orcaEnabled */
            orcaEnabled?: (boolean|null);

            /** ApplicationAccessView changed */
            changed?: (boolean|null);
        }

        /** Represents an ApplicationAccessView. */
        class ApplicationAccessView implements IApplicationAccessView {

            /**
             * Constructs a new ApplicationAccessView.
             * @param [properties] Properties to set
             */
            constructor(properties?: muster.app.IApplicationAccessView);

            /** ApplicationAccessView bundles. */
            public bundles: string[];

            /** ApplicationAccessView orcaBundleId. */
            public orcaBundleId: string;

            /** ApplicationAccessView orcaEnabled. */
            public orcaEnabled: boolean;

            /** ApplicationAccessView changed. */
            public changed: boolean;

            /**
             * Creates a new ApplicationAccessView instance using the specified properties.
             * @param [properties] Properties to set
             * @returns ApplicationAccessView instance
             */
            public static create(properties?: muster.app.IApplicationAccessView): muster.app.ApplicationAccessView;

            /**
             * Encodes the specified ApplicationAccessView message. Does not implicitly {@link muster.app.ApplicationAccessView.verify|verify} messages.
             * @param message ApplicationAccessView message or plain object to encode
             * @param [writer] Writer to encode to
             * @returns Writer
             */
            public static encode(message: muster.app.IApplicationAccessView, writer?: $protobuf.Writer): $protobuf.Writer;

            /**
             * Decodes an ApplicationAccessView message from the specified reader or buffer.
             * @param reader Reader or buffer to decode from
             * @param [length] Message length if known beforehand
             * @returns ApplicationAccessView
             * @throws {Error} If the payload is not a reader or valid buffer
             * @throws {$protobuf.util.ProtocolError} If required fields are missing
             */
            public static decode(reader: ($protobuf.Reader|Uint8Array), length?: number): muster.app.ApplicationAccessView;

            /**
             * Gets the default type url for ApplicationAccessView
             * @param [typeUrlPrefix] your custom typeUrlPrefix(default "type.googleapis.com")
             * @returns The default type url
             */
            public static getTypeUrl(typeUrlPrefix?: string): string;
        }

        /** Properties of a SetPolicy. */
        interface ISetPolicy {

            /** SetPolicy policy */
            policy?: (muster.v1.IPolicy|null);
        }

        /** Represents a SetPolicy. */
        class SetPolicy implements ISetPolicy {

            /**
             * Constructs a new SetPolicy.
             * @param [properties] Properties to set
             */
            constructor(properties?: muster.app.ISetPolicy);

            /** SetPolicy policy. */
            public policy?: (muster.v1.IPolicy|null);

            /**
             * Creates a new SetPolicy instance using the specified properties.
             * @param [properties] Properties to set
             * @returns SetPolicy instance
             */
            public static create(properties?: muster.app.ISetPolicy): muster.app.SetPolicy;

            /**
             * Encodes the specified SetPolicy message. Does not implicitly {@link muster.app.SetPolicy.verify|verify} messages.
             * @param message SetPolicy message or plain object to encode
             * @param [writer] Writer to encode to
             * @returns Writer
             */
            public static encode(message: muster.app.ISetPolicy, writer?: $protobuf.Writer): $protobuf.Writer;

            /**
             * Decodes a SetPolicy message from the specified reader or buffer.
             * @param reader Reader or buffer to decode from
             * @param [length] Message length if known beforehand
             * @returns SetPolicy
             * @throws {Error} If the payload is not a reader or valid buffer
             * @throws {$protobuf.util.ProtocolError} If required fields are missing
             */
            public static decode(reader: ($protobuf.Reader|Uint8Array), length?: number): muster.app.SetPolicy;

            /**
             * Gets the default type url for SetPolicy
             * @param [typeUrlPrefix] your custom typeUrlPrefix(default "type.googleapis.com")
             * @returns The default type url
             */
            public static getTypeUrl(typeUrlPrefix?: string): string;
        }

        /** Properties of a SelectDevice. */
        interface ISelectDevice {

            /** SelectDevice deviceId */
            deviceId?: (string|null);
        }

        /** Represents a SelectDevice. */
        class SelectDevice implements ISelectDevice {

            /**
             * Constructs a new SelectDevice.
             * @param [properties] Properties to set
             */
            constructor(properties?: muster.app.ISelectDevice);

            /** SelectDevice deviceId. */
            public deviceId: string;

            /**
             * Creates a new SelectDevice instance using the specified properties.
             * @param [properties] Properties to set
             * @returns SelectDevice instance
             */
            public static create(properties?: muster.app.ISelectDevice): muster.app.SelectDevice;

            /**
             * Encodes the specified SelectDevice message. Does not implicitly {@link muster.app.SelectDevice.verify|verify} messages.
             * @param message SelectDevice message or plain object to encode
             * @param [writer] Writer to encode to
             * @returns Writer
             */
            public static encode(message: muster.app.ISelectDevice, writer?: $protobuf.Writer): $protobuf.Writer;

            /**
             * Decodes a SelectDevice message from the specified reader or buffer.
             * @param reader Reader or buffer to decode from
             * @param [length] Message length if known beforehand
             * @returns SelectDevice
             * @throws {Error} If the payload is not a reader or valid buffer
             * @throws {$protobuf.util.ProtocolError} If required fields are missing
             */
            public static decode(reader: ($protobuf.Reader|Uint8Array), length?: number): muster.app.SelectDevice;

            /**
             * Gets the default type url for SelectDevice
             * @param [typeUrlPrefix] your custom typeUrlPrefix(default "type.googleapis.com")
             * @returns The default type url
             */
            public static getTypeUrl(typeUrlPrefix?: string): string;
        }

        /** Properties of an OrcaCreate. */
        interface IOrcaCreate {

            /** OrcaCreate deviceId */
            deviceId?: (string|null);

            /** OrcaCreate directory */
            directory?: (string|null);

            /** OrcaCreate agent */
            agent?: (string|null);

            /** OrcaCreate catbossModel */
            catbossModel?: (string|null);
        }

        /** Represents an OrcaCreate. */
        class OrcaCreate implements IOrcaCreate {

            /**
             * Constructs a new OrcaCreate.
             * @param [properties] Properties to set
             */
            constructor(properties?: muster.app.IOrcaCreate);

            /** OrcaCreate deviceId. */
            public deviceId: string;

            /** OrcaCreate directory. */
            public directory: string;

            /** OrcaCreate agent. */
            public agent: string;

            /** OrcaCreate catbossModel. */
            public catbossModel: string;

            /**
             * Creates a new OrcaCreate instance using the specified properties.
             * @param [properties] Properties to set
             * @returns OrcaCreate instance
             */
            public static create(properties?: muster.app.IOrcaCreate): muster.app.OrcaCreate;

            /**
             * Encodes the specified OrcaCreate message. Does not implicitly {@link muster.app.OrcaCreate.verify|verify} messages.
             * @param message OrcaCreate message or plain object to encode
             * @param [writer] Writer to encode to
             * @returns Writer
             */
            public static encode(message: muster.app.IOrcaCreate, writer?: $protobuf.Writer): $protobuf.Writer;

            /**
             * Decodes an OrcaCreate message from the specified reader or buffer.
             * @param reader Reader or buffer to decode from
             * @param [length] Message length if known beforehand
             * @returns OrcaCreate
             * @throws {Error} If the payload is not a reader or valid buffer
             * @throws {$protobuf.util.ProtocolError} If required fields are missing
             */
            public static decode(reader: ($protobuf.Reader|Uint8Array), length?: number): muster.app.OrcaCreate;

            /**
             * Gets the default type url for OrcaCreate
             * @param [typeUrlPrefix] your custom typeUrlPrefix(default "type.googleapis.com")
             * @returns The default type url
             */
            public static getTypeUrl(typeUrlPrefix?: string): string;
        }

        /** Properties of a NativeCreate. */
        interface INativeCreate {

            /** NativeCreate deviceId */
            deviceId?: (string|null);

            /** NativeCreate provider */
            provider?: (string|null);

            /** NativeCreate directory */
            directory?: (string|null);

            /** NativeCreate prompt */
            prompt?: (string|null);
        }

        /** Represents a NativeCreate. */
        class NativeCreate implements INativeCreate {

            /**
             * Constructs a new NativeCreate.
             * @param [properties] Properties to set
             */
            constructor(properties?: muster.app.INativeCreate);

            /** NativeCreate deviceId. */
            public deviceId: string;

            /** NativeCreate provider. */
            public provider: string;

            /** NativeCreate directory. */
            public directory: string;

            /** NativeCreate prompt. */
            public prompt: string;

            /**
             * Creates a new NativeCreate instance using the specified properties.
             * @param [properties] Properties to set
             * @returns NativeCreate instance
             */
            public static create(properties?: muster.app.INativeCreate): muster.app.NativeCreate;

            /**
             * Encodes the specified NativeCreate message. Does not implicitly {@link muster.app.NativeCreate.verify|verify} messages.
             * @param message NativeCreate message or plain object to encode
             * @param [writer] Writer to encode to
             * @returns Writer
             */
            public static encode(message: muster.app.INativeCreate, writer?: $protobuf.Writer): $protobuf.Writer;

            /**
             * Decodes a NativeCreate message from the specified reader or buffer.
             * @param reader Reader or buffer to decode from
             * @param [length] Message length if known beforehand
             * @returns NativeCreate
             * @throws {Error} If the payload is not a reader or valid buffer
             * @throws {$protobuf.util.ProtocolError} If required fields are missing
             */
            public static decode(reader: ($protobuf.Reader|Uint8Array), length?: number): muster.app.NativeCreate;

            /**
             * Gets the default type url for NativeCreate
             * @param [typeUrlPrefix] your custom typeUrlPrefix(default "type.googleapis.com")
             * @returns The default type url
             */
            public static getTypeUrl(typeUrlPrefix?: string): string;
        }

        /** Properties of an AgentCatalogAction. */
        interface IAgentCatalogAction {

            /** AgentCatalogAction kind */
            kind?: (muster.app.AgentCatalogAction.Kind|null);

            /** AgentCatalogAction value */
            value?: (string|null);
        }

        /** Represents an AgentCatalogAction. */
        class AgentCatalogAction implements IAgentCatalogAction {

            /**
             * Constructs a new AgentCatalogAction.
             * @param [properties] Properties to set
             */
            constructor(properties?: muster.app.IAgentCatalogAction);

            /** AgentCatalogAction kind. */
            public kind: muster.app.AgentCatalogAction.Kind;

            /** AgentCatalogAction value. */
            public value: string;

            /**
             * Creates a new AgentCatalogAction instance using the specified properties.
             * @param [properties] Properties to set
             * @returns AgentCatalogAction instance
             */
            public static create(properties?: muster.app.IAgentCatalogAction): muster.app.AgentCatalogAction;

            /**
             * Encodes the specified AgentCatalogAction message. Does not implicitly {@link muster.app.AgentCatalogAction.verify|verify} messages.
             * @param message AgentCatalogAction message or plain object to encode
             * @param [writer] Writer to encode to
             * @returns Writer
             */
            public static encode(message: muster.app.IAgentCatalogAction, writer?: $protobuf.Writer): $protobuf.Writer;

            /**
             * Decodes an AgentCatalogAction message from the specified reader or buffer.
             * @param reader Reader or buffer to decode from
             * @param [length] Message length if known beforehand
             * @returns AgentCatalogAction
             * @throws {Error} If the payload is not a reader or valid buffer
             * @throws {$protobuf.util.ProtocolError} If required fields are missing
             */
            public static decode(reader: ($protobuf.Reader|Uint8Array), length?: number): muster.app.AgentCatalogAction;

            /**
             * Gets the default type url for AgentCatalogAction
             * @param [typeUrlPrefix] your custom typeUrlPrefix(default "type.googleapis.com")
             * @returns The default type url
             */
            public static getTypeUrl(typeUrlPrefix?: string): string;
        }

        namespace AgentCatalogAction {

            /** Kind enum. */
            enum Kind {
                SEARCH = 0,
                TOGGLE_SECTION = 1,
                TOGGLE_FAMILY = 2,
                SEARCH_MORE = 3,
                LOAD_MORE = 4
            }
        }

        /** Properties of an AgentOrganize. */
        interface IAgentOrganize {

            /** AgentOrganize rowKey */
            rowKey?: (string|null);

            /** AgentOrganize action */
            action?: (muster.v1.AgentOrganizeRequest.Action|null);

            /** AgentOrganize sectionId */
            sectionId?: (string|null);

            /** AgentOrganize name */
            name?: (string|null);
        }

        /** Represents an AgentOrganize. */
        class AgentOrganize implements IAgentOrganize {

            /**
             * Constructs a new AgentOrganize.
             * @param [properties] Properties to set
             */
            constructor(properties?: muster.app.IAgentOrganize);

            /** AgentOrganize rowKey. */
            public rowKey: string;

            /** AgentOrganize action. */
            public action: muster.v1.AgentOrganizeRequest.Action;

            /** AgentOrganize sectionId. */
            public sectionId: string;

            /** AgentOrganize name. */
            public name: string;

            /**
             * Creates a new AgentOrganize instance using the specified properties.
             * @param [properties] Properties to set
             * @returns AgentOrganize instance
             */
            public static create(properties?: muster.app.IAgentOrganize): muster.app.AgentOrganize;

            /**
             * Encodes the specified AgentOrganize message. Does not implicitly {@link muster.app.AgentOrganize.verify|verify} messages.
             * @param message AgentOrganize message or plain object to encode
             * @param [writer] Writer to encode to
             * @returns Writer
             */
            public static encode(message: muster.app.IAgentOrganize, writer?: $protobuf.Writer): $protobuf.Writer;

            /**
             * Decodes an AgentOrganize message from the specified reader or buffer.
             * @param reader Reader or buffer to decode from
             * @param [length] Message length if known beforehand
             * @returns AgentOrganize
             * @throws {Error} If the payload is not a reader or valid buffer
             * @throws {$protobuf.util.ProtocolError} If required fields are missing
             */
            public static decode(reader: ($protobuf.Reader|Uint8Array), length?: number): muster.app.AgentOrganize;

            /**
             * Gets the default type url for AgentOrganize
             * @param [typeUrlPrefix] your custom typeUrlPrefix(default "type.googleapis.com")
             * @returns The default type url
             */
            public static getTypeUrl(typeUrlPrefix?: string): string;
        }

        /** Properties of an AgentOrganizationTarget. */
        interface IAgentOrganizationTarget {

            /** AgentOrganizationTarget key */
            key?: (string|null);

            /** AgentOrganizationTarget rowKey */
            rowKey?: (string|null);

            /** AgentOrganizationTarget sectionId */
            sectionId?: (string|null);

            /** AgentOrganizationTarget title */
            title?: (string|null);
        }

        /** Represents an AgentOrganizationTarget. */
        class AgentOrganizationTarget implements IAgentOrganizationTarget {

            /**
             * Constructs a new AgentOrganizationTarget.
             * @param [properties] Properties to set
             */
            constructor(properties?: muster.app.IAgentOrganizationTarget);

            /** AgentOrganizationTarget key. */
            public key: string;

            /** AgentOrganizationTarget rowKey. */
            public rowKey: string;

            /** AgentOrganizationTarget sectionId. */
            public sectionId: string;

            /** AgentOrganizationTarget title. */
            public title: string;

            /**
             * Creates a new AgentOrganizationTarget instance using the specified properties.
             * @param [properties] Properties to set
             * @returns AgentOrganizationTarget instance
             */
            public static create(properties?: muster.app.IAgentOrganizationTarget): muster.app.AgentOrganizationTarget;

            /**
             * Encodes the specified AgentOrganizationTarget message. Does not implicitly {@link muster.app.AgentOrganizationTarget.verify|verify} messages.
             * @param message AgentOrganizationTarget message or plain object to encode
             * @param [writer] Writer to encode to
             * @returns Writer
             */
            public static encode(message: muster.app.IAgentOrganizationTarget, writer?: $protobuf.Writer): $protobuf.Writer;

            /**
             * Decodes an AgentOrganizationTarget message from the specified reader or buffer.
             * @param reader Reader or buffer to decode from
             * @param [length] Message length if known beforehand
             * @returns AgentOrganizationTarget
             * @throws {Error} If the payload is not a reader or valid buffer
             * @throws {$protobuf.util.ProtocolError} If required fields are missing
             */
            public static decode(reader: ($protobuf.Reader|Uint8Array), length?: number): muster.app.AgentOrganizationTarget;

            /**
             * Gets the default type url for AgentOrganizationTarget
             * @param [typeUrlPrefix] your custom typeUrlPrefix(default "type.googleapis.com")
             * @returns The default type url
             */
            public static getTypeUrl(typeUrlPrefix?: string): string;
        }

        /** Properties of an AgentCatalogRow. */
        interface IAgentCatalogRow {

            /** AgentCatalogRow key */
            key?: (string|null);

            /** AgentCatalogRow session */
            session?: (muster.v1.IAgentSession|null);

            /** AgentCatalogRow depth */
            depth?: (number|null);

            /** AgentCatalogRow expandable */
            expandable?: (boolean|null);

            /** AgentCatalogRow expanded */
            expanded?: (boolean|null);

            /** AgentCatalogRow parentTitle */
            parentTitle?: (string|null);

            /** AgentCatalogRow canOrganize */
            canOrganize?: (boolean|null);

            /** AgentCatalogRow organizing */
            organizing?: (boolean|null);

            /** AgentCatalogRow destinations */
            destinations?: (muster.app.IAgentOrganizationTarget[]|null);

            /** AgentCatalogRow removableSection */
            removableSection?: (string|null);

            /** AgentCatalogRow sourceLabel */
            sourceLabel?: (string|null);

            /** AgentCatalogRow launchLabel */
            launchLabel?: (string|null);

            /** AgentCatalogRow activity */
            activity?: (string|null);

            /** AgentCatalogRow activityHint */
            activityHint?: (string|null);

            /** AgentCatalogRow canArchive */
            canArchive?: (boolean|null);
        }

        /** Represents an AgentCatalogRow. */
        class AgentCatalogRow implements IAgentCatalogRow {

            /**
             * Constructs a new AgentCatalogRow.
             * @param [properties] Properties to set
             */
            constructor(properties?: muster.app.IAgentCatalogRow);

            /** AgentCatalogRow key. */
            public key: string;

            /** AgentCatalogRow session. */
            public session?: (muster.v1.IAgentSession|null);

            /** AgentCatalogRow depth. */
            public depth: number;

            /** AgentCatalogRow expandable. */
            public expandable: boolean;

            /** AgentCatalogRow expanded. */
            public expanded: boolean;

            /** AgentCatalogRow parentTitle. */
            public parentTitle: string;

            /** AgentCatalogRow canOrganize. */
            public canOrganize: boolean;

            /** AgentCatalogRow organizing. */
            public organizing: boolean;

            /** AgentCatalogRow destinations. */
            public destinations: muster.app.IAgentOrganizationTarget[];

            /** AgentCatalogRow removableSection. */
            public removableSection: string;

            /** AgentCatalogRow sourceLabel. */
            public sourceLabel: string;

            /** AgentCatalogRow launchLabel. */
            public launchLabel: string;

            /** AgentCatalogRow activity. */
            public activity: string;

            /** AgentCatalogRow activityHint. */
            public activityHint: string;

            /** AgentCatalogRow canArchive. */
            public canArchive: boolean;

            /**
             * Creates a new AgentCatalogRow instance using the specified properties.
             * @param [properties] Properties to set
             * @returns AgentCatalogRow instance
             */
            public static create(properties?: muster.app.IAgentCatalogRow): muster.app.AgentCatalogRow;

            /**
             * Encodes the specified AgentCatalogRow message. Does not implicitly {@link muster.app.AgentCatalogRow.verify|verify} messages.
             * @param message AgentCatalogRow message or plain object to encode
             * @param [writer] Writer to encode to
             * @returns Writer
             */
            public static encode(message: muster.app.IAgentCatalogRow, writer?: $protobuf.Writer): $protobuf.Writer;

            /**
             * Decodes an AgentCatalogRow message from the specified reader or buffer.
             * @param reader Reader or buffer to decode from
             * @param [length] Message length if known beforehand
             * @returns AgentCatalogRow
             * @throws {Error} If the payload is not a reader or valid buffer
             * @throws {$protobuf.util.ProtocolError} If required fields are missing
             */
            public static decode(reader: ($protobuf.Reader|Uint8Array), length?: number): muster.app.AgentCatalogRow;

            /**
             * Gets the default type url for AgentCatalogRow
             * @param [typeUrlPrefix] your custom typeUrlPrefix(default "type.googleapis.com")
             * @returns The default type url
             */
            public static getTypeUrl(typeUrlPrefix?: string): string;
        }

        /** Properties of an AgentCatalogSection. */
        interface IAgentCatalogSection {

            /** AgentCatalogSection key */
            key?: (string|null);

            /** AgentCatalogSection title */
            title?: (string|null);

            /** AgentCatalogSection subtitle */
            subtitle?: (string|null);

            /** AgentCatalogSection expanded */
            expanded?: (boolean|null);

            /** AgentCatalogSection count */
            count?: (number|null);

            /** AgentCatalogSection rows */
            rows?: (muster.app.IAgentCatalogRow[]|null);

            /** AgentCatalogSection hasMore */
            hasMore?: (boolean|null);

            /** AgentCatalogSection loadingMore */
            loadingMore?: (boolean|null);

            /** AgentCatalogSection kind */
            kind?: (string|null);

            /** AgentCatalogSection nativeTargets */
            nativeTargets?: (muster.app.IAgentOrganizationTarget[]|null);
        }

        /** Represents an AgentCatalogSection. */
        class AgentCatalogSection implements IAgentCatalogSection {

            /**
             * Constructs a new AgentCatalogSection.
             * @param [properties] Properties to set
             */
            constructor(properties?: muster.app.IAgentCatalogSection);

            /** AgentCatalogSection key. */
            public key: string;

            /** AgentCatalogSection title. */
            public title: string;

            /** AgentCatalogSection subtitle. */
            public subtitle: string;

            /** AgentCatalogSection expanded. */
            public expanded: boolean;

            /** AgentCatalogSection count. */
            public count: number;

            /** AgentCatalogSection rows. */
            public rows: muster.app.IAgentCatalogRow[];

            /** AgentCatalogSection hasMore. */
            public hasMore: boolean;

            /** AgentCatalogSection loadingMore. */
            public loadingMore: boolean;

            /** AgentCatalogSection kind. */
            public kind: string;

            /** AgentCatalogSection nativeTargets. */
            public nativeTargets: muster.app.IAgentOrganizationTarget[];

            /**
             * Creates a new AgentCatalogSection instance using the specified properties.
             * @param [properties] Properties to set
             * @returns AgentCatalogSection instance
             */
            public static create(properties?: muster.app.IAgentCatalogSection): muster.app.AgentCatalogSection;

            /**
             * Encodes the specified AgentCatalogSection message. Does not implicitly {@link muster.app.AgentCatalogSection.verify|verify} messages.
             * @param message AgentCatalogSection message or plain object to encode
             * @param [writer] Writer to encode to
             * @returns Writer
             */
            public static encode(message: muster.app.IAgentCatalogSection, writer?: $protobuf.Writer): $protobuf.Writer;

            /**
             * Decodes an AgentCatalogSection message from the specified reader or buffer.
             * @param reader Reader or buffer to decode from
             * @param [length] Message length if known beforehand
             * @returns AgentCatalogSection
             * @throws {Error} If the payload is not a reader or valid buffer
             * @throws {$protobuf.util.ProtocolError} If required fields are missing
             */
            public static decode(reader: ($protobuf.Reader|Uint8Array), length?: number): muster.app.AgentCatalogSection;

            /**
             * Gets the default type url for AgentCatalogSection
             * @param [typeUrlPrefix] your custom typeUrlPrefix(default "type.googleapis.com")
             * @returns The default type url
             */
            public static getTypeUrl(typeUrlPrefix?: string): string;
        }

        /** Properties of an OpenAgents. */
        interface IOpenAgents {

            /** OpenAgents deviceId */
            deviceId?: (string|null);
        }

        /** Represents an OpenAgents. */
        class OpenAgents implements IOpenAgents {

            /**
             * Constructs a new OpenAgents.
             * @param [properties] Properties to set
             */
            constructor(properties?: muster.app.IOpenAgents);

            /** OpenAgents deviceId. */
            public deviceId: string;

            /**
             * Creates a new OpenAgents instance using the specified properties.
             * @param [properties] Properties to set
             * @returns OpenAgents instance
             */
            public static create(properties?: muster.app.IOpenAgents): muster.app.OpenAgents;

            /**
             * Encodes the specified OpenAgents message. Does not implicitly {@link muster.app.OpenAgents.verify|verify} messages.
             * @param message OpenAgents message or plain object to encode
             * @param [writer] Writer to encode to
             * @returns Writer
             */
            public static encode(message: muster.app.IOpenAgents, writer?: $protobuf.Writer): $protobuf.Writer;

            /**
             * Decodes an OpenAgents message from the specified reader or buffer.
             * @param reader Reader or buffer to decode from
             * @param [length] Message length if known beforehand
             * @returns OpenAgents
             * @throws {Error} If the payload is not a reader or valid buffer
             * @throws {$protobuf.util.ProtocolError} If required fields are missing
             */
            public static decode(reader: ($protobuf.Reader|Uint8Array), length?: number): muster.app.OpenAgents;

            /**
             * Gets the default type url for OpenAgents
             * @param [typeUrlPrefix] your custom typeUrlPrefix(default "type.googleapis.com")
             * @returns The default type url
             */
            public static getTypeUrl(typeUrlPrefix?: string): string;
        }

        /** Properties of an OpenAgent. */
        interface IOpenAgent {

            /** OpenAgent session */
            session?: (string|null);

            /** OpenAgent deviceId */
            deviceId?: (string|null);
        }

        /** Represents an OpenAgent. */
        class OpenAgent implements IOpenAgent {

            /**
             * Constructs a new OpenAgent.
             * @param [properties] Properties to set
             */
            constructor(properties?: muster.app.IOpenAgent);

            /** OpenAgent session. */
            public session: string;

            /** OpenAgent deviceId. */
            public deviceId: string;

            /**
             * Creates a new OpenAgent instance using the specified properties.
             * @param [properties] Properties to set
             * @returns OpenAgent instance
             */
            public static create(properties?: muster.app.IOpenAgent): muster.app.OpenAgent;

            /**
             * Encodes the specified OpenAgent message. Does not implicitly {@link muster.app.OpenAgent.verify|verify} messages.
             * @param message OpenAgent message or plain object to encode
             * @param [writer] Writer to encode to
             * @returns Writer
             */
            public static encode(message: muster.app.IOpenAgent, writer?: $protobuf.Writer): $protobuf.Writer;

            /**
             * Decodes an OpenAgent message from the specified reader or buffer.
             * @param reader Reader or buffer to decode from
             * @param [length] Message length if known beforehand
             * @returns OpenAgent
             * @throws {Error} If the payload is not a reader or valid buffer
             * @throws {$protobuf.util.ProtocolError} If required fields are missing
             */
            public static decode(reader: ($protobuf.Reader|Uint8Array), length?: number): muster.app.OpenAgent;

            /**
             * Gets the default type url for OpenAgent
             * @param [typeUrlPrefix] your custom typeUrlPrefix(default "type.googleapis.com")
             * @returns The default type url
             */
            public static getTypeUrl(typeUrlPrefix?: string): string;
        }

        /** Properties of a ResolveAgentSend. */
        interface IResolveAgentSend {

            /** ResolveAgentSend token */
            token?: (string|null);

            /** ResolveAgentSend delivered */
            delivered?: (boolean|null);

            /** ResolveAgentSend dismiss */
            dismiss?: (boolean|null);
        }

        /** Represents a ResolveAgentSend. */
        class ResolveAgentSend implements IResolveAgentSend {

            /**
             * Constructs a new ResolveAgentSend.
             * @param [properties] Properties to set
             */
            constructor(properties?: muster.app.IResolveAgentSend);

            /** ResolveAgentSend token. */
            public token: string;

            /** ResolveAgentSend delivered. */
            public delivered: boolean;

            /** ResolveAgentSend dismiss. */
            public dismiss: boolean;

            /**
             * Creates a new ResolveAgentSend instance using the specified properties.
             * @param [properties] Properties to set
             * @returns ResolveAgentSend instance
             */
            public static create(properties?: muster.app.IResolveAgentSend): muster.app.ResolveAgentSend;

            /**
             * Encodes the specified ResolveAgentSend message. Does not implicitly {@link muster.app.ResolveAgentSend.verify|verify} messages.
             * @param message ResolveAgentSend message or plain object to encode
             * @param [writer] Writer to encode to
             * @returns Writer
             */
            public static encode(message: muster.app.IResolveAgentSend, writer?: $protobuf.Writer): $protobuf.Writer;

            /**
             * Decodes a ResolveAgentSend message from the specified reader or buffer.
             * @param reader Reader or buffer to decode from
             * @param [length] Message length if known beforehand
             * @returns ResolveAgentSend
             * @throws {Error} If the payload is not a reader or valid buffer
             * @throws {$protobuf.util.ProtocolError} If required fields are missing
             */
            public static decode(reader: ($protobuf.Reader|Uint8Array), length?: number): muster.app.ResolveAgentSend;

            /**
             * Gets the default type url for ResolveAgentSend
             * @param [typeUrlPrefix] your custom typeUrlPrefix(default "type.googleapis.com")
             * @returns The default type url
             */
            public static getTypeUrl(typeUrlPrefix?: string): string;
        }

        /** Properties of an AgentSend. */
        interface IAgentSend {

            /** AgentSend text */
            text?: (string|null);

            /** AgentSend attachments */
            attachments?: (muster.v1.IAgentAttachment[]|null);

            /** AgentSend draftId */
            draftId?: (string|null);

            /** AgentSend releaseUnconfirmed */
            releaseUnconfirmed?: (string|null);
        }

        /** Represents an AgentSend. */
        class AgentSend implements IAgentSend {

            /**
             * Constructs a new AgentSend.
             * @param [properties] Properties to set
             */
            constructor(properties?: muster.app.IAgentSend);

            /** AgentSend text. */
            public text: string;

            /** AgentSend attachments. */
            public attachments: muster.v1.IAgentAttachment[];

            /** AgentSend draftId. */
            public draftId: string;

            /** AgentSend releaseUnconfirmed. */
            public releaseUnconfirmed: string;

            /**
             * Creates a new AgentSend instance using the specified properties.
             * @param [properties] Properties to set
             * @returns AgentSend instance
             */
            public static create(properties?: muster.app.IAgentSend): muster.app.AgentSend;

            /**
             * Encodes the specified AgentSend message. Does not implicitly {@link muster.app.AgentSend.verify|verify} messages.
             * @param message AgentSend message or plain object to encode
             * @param [writer] Writer to encode to
             * @returns Writer
             */
            public static encode(message: muster.app.IAgentSend, writer?: $protobuf.Writer): $protobuf.Writer;

            /**
             * Decodes an AgentSend message from the specified reader or buffer.
             * @param reader Reader or buffer to decode from
             * @param [length] Message length if known beforehand
             * @returns AgentSend
             * @throws {Error} If the payload is not a reader or valid buffer
             * @throws {$protobuf.util.ProtocolError} If required fields are missing
             */
            public static decode(reader: ($protobuf.Reader|Uint8Array), length?: number): muster.app.AgentSend;

            /**
             * Gets the default type url for AgentSend
             * @param [typeUrlPrefix] your custom typeUrlPrefix(default "type.googleapis.com")
             * @returns The default type url
             */
            public static getTypeUrl(typeUrlPrefix?: string): string;
        }

        /** Properties of a ChatDraft. */
        interface IChatDraft {

            /** ChatDraft key */
            key?: (string|null);

            /** ChatDraft text */
            text?: (string|null);

            /** ChatDraft revision */
            revision?: (string|null);
        }

        /** Represents a ChatDraft. */
        class ChatDraft implements IChatDraft {

            /**
             * Constructs a new ChatDraft.
             * @param [properties] Properties to set
             */
            constructor(properties?: muster.app.IChatDraft);

            /** ChatDraft key. */
            public key: string;

            /** ChatDraft text. */
            public text: string;

            /** ChatDraft revision. */
            public revision: string;

            /**
             * Creates a new ChatDraft instance using the specified properties.
             * @param [properties] Properties to set
             * @returns ChatDraft instance
             */
            public static create(properties?: muster.app.IChatDraft): muster.app.ChatDraft;

            /**
             * Encodes the specified ChatDraft message. Does not implicitly {@link muster.app.ChatDraft.verify|verify} messages.
             * @param message ChatDraft message or plain object to encode
             * @param [writer] Writer to encode to
             * @returns Writer
             */
            public static encode(message: muster.app.IChatDraft, writer?: $protobuf.Writer): $protobuf.Writer;

            /**
             * Decodes a ChatDraft message from the specified reader or buffer.
             * @param reader Reader or buffer to decode from
             * @param [length] Message length if known beforehand
             * @returns ChatDraft
             * @throws {Error} If the payload is not a reader or valid buffer
             * @throws {$protobuf.util.ProtocolError} If required fields are missing
             */
            public static decode(reader: ($protobuf.Reader|Uint8Array), length?: number): muster.app.ChatDraft;

            /**
             * Gets the default type url for ChatDraft
             * @param [typeUrlPrefix] your custom typeUrlPrefix(default "type.googleapis.com")
             * @returns The default type url
             */
            public static getTypeUrl(typeUrlPrefix?: string): string;
        }

        /** Properties of a ComposerAction. */
        interface IComposerAction {

            /** ComposerAction draft */
            draft?: (muster.app.IChatDraft|null);

            /** ComposerAction action */
            action?: (muster.app.IIntent|null);
        }

        /** Represents a ComposerAction. */
        class ComposerAction implements IComposerAction {

            /**
             * Constructs a new ComposerAction.
             * @param [properties] Properties to set
             */
            constructor(properties?: muster.app.IComposerAction);

            /** ComposerAction draft. */
            public draft?: (muster.app.IChatDraft|null);

            /** ComposerAction action. */
            public action?: (muster.app.IIntent|null);

            /**
             * Creates a new ComposerAction instance using the specified properties.
             * @param [properties] Properties to set
             * @returns ComposerAction instance
             */
            public static create(properties?: muster.app.IComposerAction): muster.app.ComposerAction;

            /**
             * Encodes the specified ComposerAction message. Does not implicitly {@link muster.app.ComposerAction.verify|verify} messages.
             * @param message ComposerAction message or plain object to encode
             * @param [writer] Writer to encode to
             * @returns Writer
             */
            public static encode(message: muster.app.IComposerAction, writer?: $protobuf.Writer): $protobuf.Writer;

            /**
             * Decodes a ComposerAction message from the specified reader or buffer.
             * @param reader Reader or buffer to decode from
             * @param [length] Message length if known beforehand
             * @returns ComposerAction
             * @throws {Error} If the payload is not a reader or valid buffer
             * @throws {$protobuf.util.ProtocolError} If required fields are missing
             */
            public static decode(reader: ($protobuf.Reader|Uint8Array), length?: number): muster.app.ComposerAction;

            /**
             * Gets the default type url for ComposerAction
             * @param [typeUrlPrefix] your custom typeUrlPrefix(default "type.googleapis.com")
             * @returns The default type url
             */
            public static getTypeUrl(typeUrlPrefix?: string): string;
        }

        /** Properties of an AgentRespond. */
        interface IAgentRespond {

            /** AgentRespond interaction */
            interaction?: (string|null);

            /** AgentRespond option */
            option?: (string|null);

            /** AgentRespond answer */
            answer?: (string|null);

            /** AgentRespond answers */
            answers?: (muster.v1.IQuestionAnswer[]|null);
        }

        /** Represents an AgentRespond. */
        class AgentRespond implements IAgentRespond {

            /**
             * Constructs a new AgentRespond.
             * @param [properties] Properties to set
             */
            constructor(properties?: muster.app.IAgentRespond);

            /** AgentRespond interaction. */
            public interaction: string;

            /** AgentRespond option. */
            public option: string;

            /** AgentRespond answer. */
            public answer: string;

            /** AgentRespond answers. */
            public answers: muster.v1.IQuestionAnswer[];

            /**
             * Creates a new AgentRespond instance using the specified properties.
             * @param [properties] Properties to set
             * @returns AgentRespond instance
             */
            public static create(properties?: muster.app.IAgentRespond): muster.app.AgentRespond;

            /**
             * Encodes the specified AgentRespond message. Does not implicitly {@link muster.app.AgentRespond.verify|verify} messages.
             * @param message AgentRespond message or plain object to encode
             * @param [writer] Writer to encode to
             * @returns Writer
             */
            public static encode(message: muster.app.IAgentRespond, writer?: $protobuf.Writer): $protobuf.Writer;

            /**
             * Decodes an AgentRespond message from the specified reader or buffer.
             * @param reader Reader or buffer to decode from
             * @param [length] Message length if known beforehand
             * @returns AgentRespond
             * @throws {Error} If the payload is not a reader or valid buffer
             * @throws {$protobuf.util.ProtocolError} If required fields are missing
             */
            public static decode(reader: ($protobuf.Reader|Uint8Array), length?: number): muster.app.AgentRespond;

            /**
             * Gets the default type url for AgentRespond
             * @param [typeUrlPrefix] your custom typeUrlPrefix(default "type.googleapis.com")
             * @returns The default type url
             */
            public static getTypeUrl(typeUrlPrefix?: string): string;
        }

        /** Properties of an AgentInterrupt. */
        interface IAgentInterrupt {
        }

        /** Represents an AgentInterrupt. */
        class AgentInterrupt implements IAgentInterrupt {

            /**
             * Constructs a new AgentInterrupt.
             * @param [properties] Properties to set
             */
            constructor(properties?: muster.app.IAgentInterrupt);

            /**
             * Creates a new AgentInterrupt instance using the specified properties.
             * @param [properties] Properties to set
             * @returns AgentInterrupt instance
             */
            public static create(properties?: muster.app.IAgentInterrupt): muster.app.AgentInterrupt;

            /**
             * Encodes the specified AgentInterrupt message. Does not implicitly {@link muster.app.AgentInterrupt.verify|verify} messages.
             * @param message AgentInterrupt message or plain object to encode
             * @param [writer] Writer to encode to
             * @returns Writer
             */
            public static encode(message: muster.app.IAgentInterrupt, writer?: $protobuf.Writer): $protobuf.Writer;

            /**
             * Decodes an AgentInterrupt message from the specified reader or buffer.
             * @param reader Reader or buffer to decode from
             * @param [length] Message length if known beforehand
             * @returns AgentInterrupt
             * @throws {Error} If the payload is not a reader or valid buffer
             * @throws {$protobuf.util.ProtocolError} If required fields are missing
             */
            public static decode(reader: ($protobuf.Reader|Uint8Array), length?: number): muster.app.AgentInterrupt;

            /**
             * Gets the default type url for AgentInterrupt
             * @param [typeUrlPrefix] your custom typeUrlPrefix(default "type.googleapis.com")
             * @returns The default type url
             */
            public static getTypeUrl(typeUrlPrefix?: string): string;
        }

        /** Properties of an AgentLoadEarlier. */
        interface IAgentLoadEarlier {

            /** AgentLoadEarlier all */
            all?: (boolean|null);

            /** AgentLoadEarlier latest */
            latest?: (boolean|null);

            /** AgentLoadEarlier newer */
            newer?: (boolean|null);
        }

        /** Represents an AgentLoadEarlier. */
        class AgentLoadEarlier implements IAgentLoadEarlier {

            /**
             * Constructs a new AgentLoadEarlier.
             * @param [properties] Properties to set
             */
            constructor(properties?: muster.app.IAgentLoadEarlier);

            /** AgentLoadEarlier all. */
            public all: boolean;

            /** AgentLoadEarlier latest. */
            public latest: boolean;

            /** AgentLoadEarlier newer. */
            public newer: boolean;

            /**
             * Creates a new AgentLoadEarlier instance using the specified properties.
             * @param [properties] Properties to set
             * @returns AgentLoadEarlier instance
             */
            public static create(properties?: muster.app.IAgentLoadEarlier): muster.app.AgentLoadEarlier;

            /**
             * Encodes the specified AgentLoadEarlier message. Does not implicitly {@link muster.app.AgentLoadEarlier.verify|verify} messages.
             * @param message AgentLoadEarlier message or plain object to encode
             * @param [writer] Writer to encode to
             * @returns Writer
             */
            public static encode(message: muster.app.IAgentLoadEarlier, writer?: $protobuf.Writer): $protobuf.Writer;

            /**
             * Decodes an AgentLoadEarlier message from the specified reader or buffer.
             * @param reader Reader or buffer to decode from
             * @param [length] Message length if known beforehand
             * @returns AgentLoadEarlier
             * @throws {Error} If the payload is not a reader or valid buffer
             * @throws {$protobuf.util.ProtocolError} If required fields are missing
             */
            public static decode(reader: ($protobuf.Reader|Uint8Array), length?: number): muster.app.AgentLoadEarlier;

            /**
             * Gets the default type url for AgentLoadEarlier
             * @param [typeUrlPrefix] your custom typeUrlPrefix(default "type.googleapis.com")
             * @returns The default type url
             */
            public static getTypeUrl(typeUrlPrefix?: string): string;
        }

        /** Properties of an AgentLoadWork. */
        interface IAgentLoadWork {

            /** AgentLoadWork block */
            block?: (string|null);
        }

        /** Represents an AgentLoadWork. */
        class AgentLoadWork implements IAgentLoadWork {

            /**
             * Constructs a new AgentLoadWork.
             * @param [properties] Properties to set
             */
            constructor(properties?: muster.app.IAgentLoadWork);

            /** AgentLoadWork block. */
            public block: string;

            /**
             * Creates a new AgentLoadWork instance using the specified properties.
             * @param [properties] Properties to set
             * @returns AgentLoadWork instance
             */
            public static create(properties?: muster.app.IAgentLoadWork): muster.app.AgentLoadWork;

            /**
             * Encodes the specified AgentLoadWork message. Does not implicitly {@link muster.app.AgentLoadWork.verify|verify} messages.
             * @param message AgentLoadWork message or plain object to encode
             * @param [writer] Writer to encode to
             * @returns Writer
             */
            public static encode(message: muster.app.IAgentLoadWork, writer?: $protobuf.Writer): $protobuf.Writer;

            /**
             * Decodes an AgentLoadWork message from the specified reader or buffer.
             * @param reader Reader or buffer to decode from
             * @param [length] Message length if known beforehand
             * @returns AgentLoadWork
             * @throws {Error} If the payload is not a reader or valid buffer
             * @throws {$protobuf.util.ProtocolError} If required fields are missing
             */
            public static decode(reader: ($protobuf.Reader|Uint8Array), length?: number): muster.app.AgentLoadWork;

            /**
             * Gets the default type url for AgentLoadWork
             * @param [typeUrlPrefix] your custom typeUrlPrefix(default "type.googleapis.com")
             * @returns The default type url
             */
            public static getTypeUrl(typeUrlPrefix?: string): string;
        }

        /** Properties of an OpenDesktopChats. */
        interface IOpenDesktopChats {

            /** OpenDesktopChats provider */
            provider?: (string|null);
        }

        /** Represents an OpenDesktopChats. */
        class OpenDesktopChats implements IOpenDesktopChats {

            /**
             * Constructs a new OpenDesktopChats.
             * @param [properties] Properties to set
             */
            constructor(properties?: muster.app.IOpenDesktopChats);

            /** OpenDesktopChats provider. */
            public provider: string;

            /**
             * Creates a new OpenDesktopChats instance using the specified properties.
             * @param [properties] Properties to set
             * @returns OpenDesktopChats instance
             */
            public static create(properties?: muster.app.IOpenDesktopChats): muster.app.OpenDesktopChats;

            /**
             * Encodes the specified OpenDesktopChats message. Does not implicitly {@link muster.app.OpenDesktopChats.verify|verify} messages.
             * @param message OpenDesktopChats message or plain object to encode
             * @param [writer] Writer to encode to
             * @returns Writer
             */
            public static encode(message: muster.app.IOpenDesktopChats, writer?: $protobuf.Writer): $protobuf.Writer;

            /**
             * Decodes an OpenDesktopChats message from the specified reader or buffer.
             * @param reader Reader or buffer to decode from
             * @param [length] Message length if known beforehand
             * @returns OpenDesktopChats
             * @throws {Error} If the payload is not a reader or valid buffer
             * @throws {$protobuf.util.ProtocolError} If required fields are missing
             */
            public static decode(reader: ($protobuf.Reader|Uint8Array), length?: number): muster.app.OpenDesktopChats;

            /**
             * Gets the default type url for OpenDesktopChats
             * @param [typeUrlPrefix] your custom typeUrlPrefix(default "type.googleapis.com")
             * @returns The default type url
             */
            public static getTypeUrl(typeUrlPrefix?: string): string;
        }

        /** Properties of a ChatOptionsLoad. */
        interface IChatOptionsLoad {
        }

        /** Represents a ChatOptionsLoad. */
        class ChatOptionsLoad implements IChatOptionsLoad {

            /**
             * Constructs a new ChatOptionsLoad.
             * @param [properties] Properties to set
             */
            constructor(properties?: muster.app.IChatOptionsLoad);

            /**
             * Creates a new ChatOptionsLoad instance using the specified properties.
             * @param [properties] Properties to set
             * @returns ChatOptionsLoad instance
             */
            public static create(properties?: muster.app.IChatOptionsLoad): muster.app.ChatOptionsLoad;

            /**
             * Encodes the specified ChatOptionsLoad message. Does not implicitly {@link muster.app.ChatOptionsLoad.verify|verify} messages.
             * @param message ChatOptionsLoad message or plain object to encode
             * @param [writer] Writer to encode to
             * @returns Writer
             */
            public static encode(message: muster.app.IChatOptionsLoad, writer?: $protobuf.Writer): $protobuf.Writer;

            /**
             * Decodes a ChatOptionsLoad message from the specified reader or buffer.
             * @param reader Reader or buffer to decode from
             * @param [length] Message length if known beforehand
             * @returns ChatOptionsLoad
             * @throws {Error} If the payload is not a reader or valid buffer
             * @throws {$protobuf.util.ProtocolError} If required fields are missing
             */
            public static decode(reader: ($protobuf.Reader|Uint8Array), length?: number): muster.app.ChatOptionsLoad;

            /**
             * Gets the default type url for ChatOptionsLoad
             * @param [typeUrlPrefix] your custom typeUrlPrefix(default "type.googleapis.com")
             * @returns The default type url
             */
            public static getTypeUrl(typeUrlPrefix?: string): string;
        }

        /** Properties of a SideChatAction. */
        interface ISideChatAction {

            /** SideChatAction end */
            end?: (boolean|null);
        }

        /** Represents a SideChatAction. */
        class SideChatAction implements ISideChatAction {

            /**
             * Constructs a new SideChatAction.
             * @param [properties] Properties to set
             */
            constructor(properties?: muster.app.ISideChatAction);

            /** SideChatAction end. */
            public end: boolean;

            /**
             * Creates a new SideChatAction instance using the specified properties.
             * @param [properties] Properties to set
             * @returns SideChatAction instance
             */
            public static create(properties?: muster.app.ISideChatAction): muster.app.SideChatAction;

            /**
             * Encodes the specified SideChatAction message. Does not implicitly {@link muster.app.SideChatAction.verify|verify} messages.
             * @param message SideChatAction message or plain object to encode
             * @param [writer] Writer to encode to
             * @returns Writer
             */
            public static encode(message: muster.app.ISideChatAction, writer?: $protobuf.Writer): $protobuf.Writer;

            /**
             * Decodes a SideChatAction message from the specified reader or buffer.
             * @param reader Reader or buffer to decode from
             * @param [length] Message length if known beforehand
             * @returns SideChatAction
             * @throws {Error} If the payload is not a reader or valid buffer
             * @throws {$protobuf.util.ProtocolError} If required fields are missing
             */
            public static decode(reader: ($protobuf.Reader|Uint8Array), length?: number): muster.app.SideChatAction;

            /**
             * Gets the default type url for SideChatAction
             * @param [typeUrlPrefix] your custom typeUrlPrefix(default "type.googleapis.com")
             * @returns The default type url
             */
            public static getTypeUrl(typeUrlPrefix?: string): string;
        }

        /** Properties of a ComposerComplete. */
        interface IComposerComplete {
        }

        /** Represents a ComposerComplete. */
        class ComposerComplete implements IComposerComplete {

            /**
             * Constructs a new ComposerComplete.
             * @param [properties] Properties to set
             */
            constructor(properties?: muster.app.IComposerComplete);

            /**
             * Creates a new ComposerComplete instance using the specified properties.
             * @param [properties] Properties to set
             * @returns ComposerComplete instance
             */
            public static create(properties?: muster.app.IComposerComplete): muster.app.ComposerComplete;

            /**
             * Encodes the specified ComposerComplete message. Does not implicitly {@link muster.app.ComposerComplete.verify|verify} messages.
             * @param message ComposerComplete message or plain object to encode
             * @param [writer] Writer to encode to
             * @returns Writer
             */
            public static encode(message: muster.app.IComposerComplete, writer?: $protobuf.Writer): $protobuf.Writer;

            /**
             * Decodes a ComposerComplete message from the specified reader or buffer.
             * @param reader Reader or buffer to decode from
             * @param [length] Message length if known beforehand
             * @returns ComposerComplete
             * @throws {Error} If the payload is not a reader or valid buffer
             * @throws {$protobuf.util.ProtocolError} If required fields are missing
             */
            public static decode(reader: ($protobuf.Reader|Uint8Array), length?: number): muster.app.ComposerComplete;

            /**
             * Gets the default type url for ComposerComplete
             * @param [typeUrlPrefix] your custom typeUrlPrefix(default "type.googleapis.com")
             * @returns The default type url
             */
            public static getTypeUrl(typeUrlPrefix?: string): string;
        }

        /** Properties of a ChatSetOptions. */
        interface IChatSetOptions {

            /** ChatSetOptions model */
            model?: (string|null);

            /** ChatSetOptions effort */
            effort?: (string|null);
        }

        /** Represents a ChatSetOptions. */
        class ChatSetOptions implements IChatSetOptions {

            /**
             * Constructs a new ChatSetOptions.
             * @param [properties] Properties to set
             */
            constructor(properties?: muster.app.IChatSetOptions);

            /** ChatSetOptions model. */
            public model: string;

            /** ChatSetOptions effort. */
            public effort: string;

            /**
             * Creates a new ChatSetOptions instance using the specified properties.
             * @param [properties] Properties to set
             * @returns ChatSetOptions instance
             */
            public static create(properties?: muster.app.IChatSetOptions): muster.app.ChatSetOptions;

            /**
             * Encodes the specified ChatSetOptions message. Does not implicitly {@link muster.app.ChatSetOptions.verify|verify} messages.
             * @param message ChatSetOptions message or plain object to encode
             * @param [writer] Writer to encode to
             * @returns Writer
             */
            public static encode(message: muster.app.IChatSetOptions, writer?: $protobuf.Writer): $protobuf.Writer;

            /**
             * Decodes a ChatSetOptions message from the specified reader or buffer.
             * @param reader Reader or buffer to decode from
             * @param [length] Message length if known beforehand
             * @returns ChatSetOptions
             * @throws {Error} If the payload is not a reader or valid buffer
             * @throws {$protobuf.util.ProtocolError} If required fields are missing
             */
            public static decode(reader: ($protobuf.Reader|Uint8Array), length?: number): muster.app.ChatSetOptions;

            /**
             * Gets the default type url for ChatSetOptions
             * @param [typeUrlPrefix] your custom typeUrlPrefix(default "type.googleapis.com")
             * @returns The default type url
             */
            public static getTypeUrl(typeUrlPrefix?: string): string;
        }

        /** Properties of a DesktopChatOpen. */
        interface IDesktopChatOpen {

            /** DesktopChatOpen chat */
            chat?: (string|null);

            /** DesktopChatOpen desktop */
            desktop?: (boolean|null);
        }

        /** Represents a DesktopChatOpen. */
        class DesktopChatOpen implements IDesktopChatOpen {

            /**
             * Constructs a new DesktopChatOpen.
             * @param [properties] Properties to set
             */
            constructor(properties?: muster.app.IDesktopChatOpen);

            /** DesktopChatOpen chat. */
            public chat: string;

            /** DesktopChatOpen desktop. */
            public desktop: boolean;

            /**
             * Creates a new DesktopChatOpen instance using the specified properties.
             * @param [properties] Properties to set
             * @returns DesktopChatOpen instance
             */
            public static create(properties?: muster.app.IDesktopChatOpen): muster.app.DesktopChatOpen;

            /**
             * Encodes the specified DesktopChatOpen message. Does not implicitly {@link muster.app.DesktopChatOpen.verify|verify} messages.
             * @param message DesktopChatOpen message or plain object to encode
             * @param [writer] Writer to encode to
             * @returns Writer
             */
            public static encode(message: muster.app.IDesktopChatOpen, writer?: $protobuf.Writer): $protobuf.Writer;

            /**
             * Decodes a DesktopChatOpen message from the specified reader or buffer.
             * @param reader Reader or buffer to decode from
             * @param [length] Message length if known beforehand
             * @returns DesktopChatOpen
             * @throws {Error} If the payload is not a reader or valid buffer
             * @throws {$protobuf.util.ProtocolError} If required fields are missing
             */
            public static decode(reader: ($protobuf.Reader|Uint8Array), length?: number): muster.app.DesktopChatOpen;

            /**
             * Gets the default type url for DesktopChatOpen
             * @param [typeUrlPrefix] your custom typeUrlPrefix(default "type.googleapis.com")
             * @returns The default type url
             */
            public static getTypeUrl(typeUrlPrefix?: string): string;
        }

        /** Properties of an OpenTerminals. */
        interface IOpenTerminals {

            /** OpenTerminals deviceId */
            deviceId?: (string|null);
        }

        /** Represents an OpenTerminals. */
        class OpenTerminals implements IOpenTerminals {

            /**
             * Constructs a new OpenTerminals.
             * @param [properties] Properties to set
             */
            constructor(properties?: muster.app.IOpenTerminals);

            /** OpenTerminals deviceId. */
            public deviceId: string;

            /**
             * Creates a new OpenTerminals instance using the specified properties.
             * @param [properties] Properties to set
             * @returns OpenTerminals instance
             */
            public static create(properties?: muster.app.IOpenTerminals): muster.app.OpenTerminals;

            /**
             * Encodes the specified OpenTerminals message. Does not implicitly {@link muster.app.OpenTerminals.verify|verify} messages.
             * @param message OpenTerminals message or plain object to encode
             * @param [writer] Writer to encode to
             * @returns Writer
             */
            public static encode(message: muster.app.IOpenTerminals, writer?: $protobuf.Writer): $protobuf.Writer;

            /**
             * Decodes an OpenTerminals message from the specified reader or buffer.
             * @param reader Reader or buffer to decode from
             * @param [length] Message length if known beforehand
             * @returns OpenTerminals
             * @throws {Error} If the payload is not a reader or valid buffer
             * @throws {$protobuf.util.ProtocolError} If required fields are missing
             */
            public static decode(reader: ($protobuf.Reader|Uint8Array), length?: number): muster.app.OpenTerminals;

            /**
             * Gets the default type url for OpenTerminals
             * @param [typeUrlPrefix] your custom typeUrlPrefix(default "type.googleapis.com")
             * @returns The default type url
             */
            public static getTypeUrl(typeUrlPrefix?: string): string;
        }

        /** Properties of an OpenTerminal. */
        interface IOpenTerminal {

            /** OpenTerminal session */
            session?: (string|null);

            /** OpenTerminal deviceId */
            deviceId?: (string|null);
        }

        /** Represents an OpenTerminal. */
        class OpenTerminal implements IOpenTerminal {

            /**
             * Constructs a new OpenTerminal.
             * @param [properties] Properties to set
             */
            constructor(properties?: muster.app.IOpenTerminal);

            /** OpenTerminal session. */
            public session: string;

            /** OpenTerminal deviceId. */
            public deviceId: string;

            /**
             * Creates a new OpenTerminal instance using the specified properties.
             * @param [properties] Properties to set
             * @returns OpenTerminal instance
             */
            public static create(properties?: muster.app.IOpenTerminal): muster.app.OpenTerminal;

            /**
             * Encodes the specified OpenTerminal message. Does not implicitly {@link muster.app.OpenTerminal.verify|verify} messages.
             * @param message OpenTerminal message or plain object to encode
             * @param [writer] Writer to encode to
             * @returns Writer
             */
            public static encode(message: muster.app.IOpenTerminal, writer?: $protobuf.Writer): $protobuf.Writer;

            /**
             * Decodes an OpenTerminal message from the specified reader or buffer.
             * @param reader Reader or buffer to decode from
             * @param [length] Message length if known beforehand
             * @returns OpenTerminal
             * @throws {Error} If the payload is not a reader or valid buffer
             * @throws {$protobuf.util.ProtocolError} If required fields are missing
             */
            public static decode(reader: ($protobuf.Reader|Uint8Array), length?: number): muster.app.OpenTerminal;

            /**
             * Gets the default type url for OpenTerminal
             * @param [typeUrlPrefix] your custom typeUrlPrefix(default "type.googleapis.com")
             * @returns The default type url
             */
            public static getTypeUrl(typeUrlPrefix?: string): string;
        }

        /** Properties of a TerminalKey. */
        interface ITerminalKey {

            /** TerminalKey key */
            key?: (string|null);
        }

        /** Represents a TerminalKey. */
        class TerminalKey implements ITerminalKey {

            /**
             * Constructs a new TerminalKey.
             * @param [properties] Properties to set
             */
            constructor(properties?: muster.app.ITerminalKey);

            /** TerminalKey key. */
            public key: string;

            /**
             * Creates a new TerminalKey instance using the specified properties.
             * @param [properties] Properties to set
             * @returns TerminalKey instance
             */
            public static create(properties?: muster.app.ITerminalKey): muster.app.TerminalKey;

            /**
             * Encodes the specified TerminalKey message. Does not implicitly {@link muster.app.TerminalKey.verify|verify} messages.
             * @param message TerminalKey message or plain object to encode
             * @param [writer] Writer to encode to
             * @returns Writer
             */
            public static encode(message: muster.app.ITerminalKey, writer?: $protobuf.Writer): $protobuf.Writer;

            /**
             * Decodes a TerminalKey message from the specified reader or buffer.
             * @param reader Reader or buffer to decode from
             * @param [length] Message length if known beforehand
             * @returns TerminalKey
             * @throws {Error} If the payload is not a reader or valid buffer
             * @throws {$protobuf.util.ProtocolError} If required fields are missing
             */
            public static decode(reader: ($protobuf.Reader|Uint8Array), length?: number): muster.app.TerminalKey;

            /**
             * Gets the default type url for TerminalKey
             * @param [typeUrlPrefix] your custom typeUrlPrefix(default "type.googleapis.com")
             * @returns The default type url
             */
            public static getTypeUrl(typeUrlPrefix?: string): string;
        }

        /** Properties of a TerminalText. */
        interface ITerminalText {

            /** TerminalText text */
            text?: (string|null);
        }

        /** Represents a TerminalText. */
        class TerminalText implements ITerminalText {

            /**
             * Constructs a new TerminalText.
             * @param [properties] Properties to set
             */
            constructor(properties?: muster.app.ITerminalText);

            /** TerminalText text. */
            public text: string;

            /**
             * Creates a new TerminalText instance using the specified properties.
             * @param [properties] Properties to set
             * @returns TerminalText instance
             */
            public static create(properties?: muster.app.ITerminalText): muster.app.TerminalText;

            /**
             * Encodes the specified TerminalText message. Does not implicitly {@link muster.app.TerminalText.verify|verify} messages.
             * @param message TerminalText message or plain object to encode
             * @param [writer] Writer to encode to
             * @returns Writer
             */
            public static encode(message: muster.app.ITerminalText, writer?: $protobuf.Writer): $protobuf.Writer;

            /**
             * Decodes a TerminalText message from the specified reader or buffer.
             * @param reader Reader or buffer to decode from
             * @param [length] Message length if known beforehand
             * @returns TerminalText
             * @throws {Error} If the payload is not a reader or valid buffer
             * @throws {$protobuf.util.ProtocolError} If required fields are missing
             */
            public static decode(reader: ($protobuf.Reader|Uint8Array), length?: number): muster.app.TerminalText;

            /**
             * Gets the default type url for TerminalText
             * @param [typeUrlPrefix] your custom typeUrlPrefix(default "type.googleapis.com")
             * @returns The default type url
             */
            public static getTypeUrl(typeUrlPrefix?: string): string;
        }

        /** Properties of a TerminalCreate. */
        interface ITerminalCreate {

            /** TerminalCreate profile */
            profile?: (string|null);

            /** TerminalCreate source */
            source?: (string|null);

            /** TerminalCreate attachManaged */
            attachManaged?: (boolean|null);
        }

        /** Represents a TerminalCreate. */
        class TerminalCreate implements ITerminalCreate {

            /**
             * Constructs a new TerminalCreate.
             * @param [properties] Properties to set
             */
            constructor(properties?: muster.app.ITerminalCreate);

            /** TerminalCreate profile. */
            public profile: string;

            /** TerminalCreate source. */
            public source: string;

            /** TerminalCreate attachManaged. */
            public attachManaged: boolean;

            /**
             * Creates a new TerminalCreate instance using the specified properties.
             * @param [properties] Properties to set
             * @returns TerminalCreate instance
             */
            public static create(properties?: muster.app.ITerminalCreate): muster.app.TerminalCreate;

            /**
             * Encodes the specified TerminalCreate message. Does not implicitly {@link muster.app.TerminalCreate.verify|verify} messages.
             * @param message TerminalCreate message or plain object to encode
             * @param [writer] Writer to encode to
             * @returns Writer
             */
            public static encode(message: muster.app.ITerminalCreate, writer?: $protobuf.Writer): $protobuf.Writer;

            /**
             * Decodes a TerminalCreate message from the specified reader or buffer.
             * @param reader Reader or buffer to decode from
             * @param [length] Message length if known beforehand
             * @returns TerminalCreate
             * @throws {Error} If the payload is not a reader or valid buffer
             * @throws {$protobuf.util.ProtocolError} If required fields are missing
             */
            public static decode(reader: ($protobuf.Reader|Uint8Array), length?: number): muster.app.TerminalCreate;

            /**
             * Gets the default type url for TerminalCreate
             * @param [typeUrlPrefix] your custom typeUrlPrefix(default "type.googleapis.com")
             * @returns The default type url
             */
            public static getTypeUrl(typeUrlPrefix?: string): string;
        }

        /** Properties of an UploadDiagnostics. */
        interface IUploadDiagnostics {

            /** UploadDiagnostics deviceId */
            deviceId?: (string|null);

            /** UploadDiagnostics kind */
            kind?: (string|null);

            /** UploadDiagnostics data */
            data?: (Uint8Array|null);
        }

        /** Represents an UploadDiagnostics. */
        class UploadDiagnostics implements IUploadDiagnostics {

            /**
             * Constructs a new UploadDiagnostics.
             * @param [properties] Properties to set
             */
            constructor(properties?: muster.app.IUploadDiagnostics);

            /** UploadDiagnostics deviceId. */
            public deviceId: string;

            /** UploadDiagnostics kind. */
            public kind: string;

            /** UploadDiagnostics data. */
            public data: Uint8Array;

            /**
             * Creates a new UploadDiagnostics instance using the specified properties.
             * @param [properties] Properties to set
             * @returns UploadDiagnostics instance
             */
            public static create(properties?: muster.app.IUploadDiagnostics): muster.app.UploadDiagnostics;

            /**
             * Encodes the specified UploadDiagnostics message. Does not implicitly {@link muster.app.UploadDiagnostics.verify|verify} messages.
             * @param message UploadDiagnostics message or plain object to encode
             * @param [writer] Writer to encode to
             * @returns Writer
             */
            public static encode(message: muster.app.IUploadDiagnostics, writer?: $protobuf.Writer): $protobuf.Writer;

            /**
             * Decodes an UploadDiagnostics message from the specified reader or buffer.
             * @param reader Reader or buffer to decode from
             * @param [length] Message length if known beforehand
             * @returns UploadDiagnostics
             * @throws {Error} If the payload is not a reader or valid buffer
             * @throws {$protobuf.util.ProtocolError} If required fields are missing
             */
            public static decode(reader: ($protobuf.Reader|Uint8Array), length?: number): muster.app.UploadDiagnostics;

            /**
             * Gets the default type url for UploadDiagnostics
             * @param [typeUrlPrefix] your custom typeUrlPrefix(default "type.googleapis.com")
             * @returns The default type url
             */
            public static getTypeUrl(typeUrlPrefix?: string): string;
        }

        /** Properties of a TerminalPaste. */
        interface ITerminalPaste {

            /** TerminalPaste text */
            text?: (string|null);
        }

        /** Represents a TerminalPaste. */
        class TerminalPaste implements ITerminalPaste {

            /**
             * Constructs a new TerminalPaste.
             * @param [properties] Properties to set
             */
            constructor(properties?: muster.app.ITerminalPaste);

            /** TerminalPaste text. */
            public text: string;

            /**
             * Creates a new TerminalPaste instance using the specified properties.
             * @param [properties] Properties to set
             * @returns TerminalPaste instance
             */
            public static create(properties?: muster.app.ITerminalPaste): muster.app.TerminalPaste;

            /**
             * Encodes the specified TerminalPaste message. Does not implicitly {@link muster.app.TerminalPaste.verify|verify} messages.
             * @param message TerminalPaste message or plain object to encode
             * @param [writer] Writer to encode to
             * @returns Writer
             */
            public static encode(message: muster.app.ITerminalPaste, writer?: $protobuf.Writer): $protobuf.Writer;

            /**
             * Decodes a TerminalPaste message from the specified reader or buffer.
             * @param reader Reader or buffer to decode from
             * @param [length] Message length if known beforehand
             * @returns TerminalPaste
             * @throws {Error} If the payload is not a reader or valid buffer
             * @throws {$protobuf.util.ProtocolError} If required fields are missing
             */
            public static decode(reader: ($protobuf.Reader|Uint8Array), length?: number): muster.app.TerminalPaste;

            /**
             * Gets the default type url for TerminalPaste
             * @param [typeUrlPrefix] your custom typeUrlPrefix(default "type.googleapis.com")
             * @returns The default type url
             */
            public static getTypeUrl(typeUrlPrefix?: string): string;
        }

        /** Properties of a TerminalResize. */
        interface ITerminalResize {

            /** TerminalResize cols */
            cols?: (number|null);

            /** TerminalResize rows */
            rows?: (number|null);
        }

        /** Represents a TerminalResize. */
        class TerminalResize implements ITerminalResize {

            /**
             * Constructs a new TerminalResize.
             * @param [properties] Properties to set
             */
            constructor(properties?: muster.app.ITerminalResize);

            /** TerminalResize cols. */
            public cols: number;

            /** TerminalResize rows. */
            public rows: number;

            /**
             * Creates a new TerminalResize instance using the specified properties.
             * @param [properties] Properties to set
             * @returns TerminalResize instance
             */
            public static create(properties?: muster.app.ITerminalResize): muster.app.TerminalResize;

            /**
             * Encodes the specified TerminalResize message. Does not implicitly {@link muster.app.TerminalResize.verify|verify} messages.
             * @param message TerminalResize message or plain object to encode
             * @param [writer] Writer to encode to
             * @returns Writer
             */
            public static encode(message: muster.app.ITerminalResize, writer?: $protobuf.Writer): $protobuf.Writer;

            /**
             * Decodes a TerminalResize message from the specified reader or buffer.
             * @param reader Reader or buffer to decode from
             * @param [length] Message length if known beforehand
             * @returns TerminalResize
             * @throws {Error} If the payload is not a reader or valid buffer
             * @throws {$protobuf.util.ProtocolError} If required fields are missing
             */
            public static decode(reader: ($protobuf.Reader|Uint8Array), length?: number): muster.app.TerminalResize;

            /**
             * Gets the default type url for TerminalResize
             * @param [typeUrlPrefix] your custom typeUrlPrefix(default "type.googleapis.com")
             * @returns The default type url
             */
            public static getTypeUrl(typeUrlPrefix?: string): string;
        }

        /** Properties of an OpenSsh. */
        interface IOpenSsh {

            /** OpenSsh port */
            port?: (number|null);

            /** OpenSsh user */
            user?: (string|null);

            /** OpenSsh cols */
            cols?: (number|null);

            /** OpenSsh rows */
            rows?: (number|null);
        }

        /** Represents an OpenSsh. */
        class OpenSsh implements IOpenSsh {

            /**
             * Constructs a new OpenSsh.
             * @param [properties] Properties to set
             */
            constructor(properties?: muster.app.IOpenSsh);

            /** OpenSsh port. */
            public port: number;

            /** OpenSsh user. */
            public user: string;

            /** OpenSsh cols. */
            public cols: number;

            /** OpenSsh rows. */
            public rows: number;

            /**
             * Creates a new OpenSsh instance using the specified properties.
             * @param [properties] Properties to set
             * @returns OpenSsh instance
             */
            public static create(properties?: muster.app.IOpenSsh): muster.app.OpenSsh;

            /**
             * Encodes the specified OpenSsh message. Does not implicitly {@link muster.app.OpenSsh.verify|verify} messages.
             * @param message OpenSsh message or plain object to encode
             * @param [writer] Writer to encode to
             * @returns Writer
             */
            public static encode(message: muster.app.IOpenSsh, writer?: $protobuf.Writer): $protobuf.Writer;

            /**
             * Decodes an OpenSsh message from the specified reader or buffer.
             * @param reader Reader or buffer to decode from
             * @param [length] Message length if known beforehand
             * @returns OpenSsh
             * @throws {Error} If the payload is not a reader or valid buffer
             * @throws {$protobuf.util.ProtocolError} If required fields are missing
             */
            public static decode(reader: ($protobuf.Reader|Uint8Array), length?: number): muster.app.OpenSsh;

            /**
             * Gets the default type url for OpenSsh
             * @param [typeUrlPrefix] your custom typeUrlPrefix(default "type.googleapis.com")
             * @returns The default type url
             */
            public static getTypeUrl(typeUrlPrefix?: string): string;
        }

        /** Properties of a CloseTerminal. */
        interface ICloseTerminal {
        }

        /** Represents a CloseTerminal. */
        class CloseTerminal implements ICloseTerminal {

            /**
             * Constructs a new CloseTerminal.
             * @param [properties] Properties to set
             */
            constructor(properties?: muster.app.ICloseTerminal);

            /**
             * Creates a new CloseTerminal instance using the specified properties.
             * @param [properties] Properties to set
             * @returns CloseTerminal instance
             */
            public static create(properties?: muster.app.ICloseTerminal): muster.app.CloseTerminal;

            /**
             * Encodes the specified CloseTerminal message. Does not implicitly {@link muster.app.CloseTerminal.verify|verify} messages.
             * @param message CloseTerminal message or plain object to encode
             * @param [writer] Writer to encode to
             * @returns Writer
             */
            public static encode(message: muster.app.ICloseTerminal, writer?: $protobuf.Writer): $protobuf.Writer;

            /**
             * Decodes a CloseTerminal message from the specified reader or buffer.
             * @param reader Reader or buffer to decode from
             * @param [length] Message length if known beforehand
             * @returns CloseTerminal
             * @throws {Error} If the payload is not a reader or valid buffer
             * @throws {$protobuf.util.ProtocolError} If required fields are missing
             */
            public static decode(reader: ($protobuf.Reader|Uint8Array), length?: number): muster.app.CloseTerminal;

            /**
             * Gets the default type url for CloseTerminal
             * @param [typeUrlPrefix] your custom typeUrlPrefix(default "type.googleapis.com")
             * @returns The default type url
             */
            public static getTypeUrl(typeUrlPrefix?: string): string;
        }

        /** Properties of an OpenFiles. */
        interface IOpenFiles {

            /** OpenFiles path */
            path?: (string|null);
        }

        /** Represents an OpenFiles. */
        class OpenFiles implements IOpenFiles {

            /**
             * Constructs a new OpenFiles.
             * @param [properties] Properties to set
             */
            constructor(properties?: muster.app.IOpenFiles);

            /** OpenFiles path. */
            public path: string;

            /**
             * Creates a new OpenFiles instance using the specified properties.
             * @param [properties] Properties to set
             * @returns OpenFiles instance
             */
            public static create(properties?: muster.app.IOpenFiles): muster.app.OpenFiles;

            /**
             * Encodes the specified OpenFiles message. Does not implicitly {@link muster.app.OpenFiles.verify|verify} messages.
             * @param message OpenFiles message or plain object to encode
             * @param [writer] Writer to encode to
             * @returns Writer
             */
            public static encode(message: muster.app.IOpenFiles, writer?: $protobuf.Writer): $protobuf.Writer;

            /**
             * Decodes an OpenFiles message from the specified reader or buffer.
             * @param reader Reader or buffer to decode from
             * @param [length] Message length if known beforehand
             * @returns OpenFiles
             * @throws {Error} If the payload is not a reader or valid buffer
             * @throws {$protobuf.util.ProtocolError} If required fields are missing
             */
            public static decode(reader: ($protobuf.Reader|Uint8Array), length?: number): muster.app.OpenFiles;

            /**
             * Gets the default type url for OpenFiles
             * @param [typeUrlPrefix] your custom typeUrlPrefix(default "type.googleapis.com")
             * @returns The default type url
             */
            public static getTypeUrl(typeUrlPrefix?: string): string;
        }

        /** Properties of an OpenFile. */
        interface IOpenFile {

            /** OpenFile path */
            path?: (string|null);
        }

        /** Represents an OpenFile. */
        class OpenFile implements IOpenFile {

            /**
             * Constructs a new OpenFile.
             * @param [properties] Properties to set
             */
            constructor(properties?: muster.app.IOpenFile);

            /** OpenFile path. */
            public path: string;

            /**
             * Creates a new OpenFile instance using the specified properties.
             * @param [properties] Properties to set
             * @returns OpenFile instance
             */
            public static create(properties?: muster.app.IOpenFile): muster.app.OpenFile;

            /**
             * Encodes the specified OpenFile message. Does not implicitly {@link muster.app.OpenFile.verify|verify} messages.
             * @param message OpenFile message or plain object to encode
             * @param [writer] Writer to encode to
             * @returns Writer
             */
            public static encode(message: muster.app.IOpenFile, writer?: $protobuf.Writer): $protobuf.Writer;

            /**
             * Decodes an OpenFile message from the specified reader or buffer.
             * @param reader Reader or buffer to decode from
             * @param [length] Message length if known beforehand
             * @returns OpenFile
             * @throws {Error} If the payload is not a reader or valid buffer
             * @throws {$protobuf.util.ProtocolError} If required fields are missing
             */
            public static decode(reader: ($protobuf.Reader|Uint8Array), length?: number): muster.app.OpenFile;

            /**
             * Gets the default type url for OpenFile
             * @param [typeUrlPrefix] your custom typeUrlPrefix(default "type.googleapis.com")
             * @returns The default type url
             */
            public static getTypeUrl(typeUrlPrefix?: string): string;
        }

        /** Properties of an OpenFileLink. */
        interface IOpenFileLink {

            /** OpenFileLink url */
            url?: (string|null);
        }

        /** Represents an OpenFileLink. */
        class OpenFileLink implements IOpenFileLink {

            /**
             * Constructs a new OpenFileLink.
             * @param [properties] Properties to set
             */
            constructor(properties?: muster.app.IOpenFileLink);

            /** OpenFileLink url. */
            public url: string;

            /**
             * Creates a new OpenFileLink instance using the specified properties.
             * @param [properties] Properties to set
             * @returns OpenFileLink instance
             */
            public static create(properties?: muster.app.IOpenFileLink): muster.app.OpenFileLink;

            /**
             * Encodes the specified OpenFileLink message. Does not implicitly {@link muster.app.OpenFileLink.verify|verify} messages.
             * @param message OpenFileLink message or plain object to encode
             * @param [writer] Writer to encode to
             * @returns Writer
             */
            public static encode(message: muster.app.IOpenFileLink, writer?: $protobuf.Writer): $protobuf.Writer;

            /**
             * Decodes an OpenFileLink message from the specified reader or buffer.
             * @param reader Reader or buffer to decode from
             * @param [length] Message length if known beforehand
             * @returns OpenFileLink
             * @throws {Error} If the payload is not a reader or valid buffer
             * @throws {$protobuf.util.ProtocolError} If required fields are missing
             */
            public static decode(reader: ($protobuf.Reader|Uint8Array), length?: number): muster.app.OpenFileLink;

            /**
             * Gets the default type url for OpenFileLink
             * @param [typeUrlPrefix] your custom typeUrlPrefix(default "type.googleapis.com")
             * @returns The default type url
             */
            public static getTypeUrl(typeUrlPrefix?: string): string;
        }

        /** Properties of an OpenChange. */
        interface IOpenChange {

            /** OpenChange summaryId */
            summaryId?: (string|null);

            /** OpenChange path */
            path?: (string|null);
        }

        /** Represents an OpenChange. */
        class OpenChange implements IOpenChange {

            /**
             * Constructs a new OpenChange.
             * @param [properties] Properties to set
             */
            constructor(properties?: muster.app.IOpenChange);

            /** OpenChange summaryId. */
            public summaryId: string;

            /** OpenChange path. */
            public path: string;

            /**
             * Creates a new OpenChange instance using the specified properties.
             * @param [properties] Properties to set
             * @returns OpenChange instance
             */
            public static create(properties?: muster.app.IOpenChange): muster.app.OpenChange;

            /**
             * Encodes the specified OpenChange message. Does not implicitly {@link muster.app.OpenChange.verify|verify} messages.
             * @param message OpenChange message or plain object to encode
             * @param [writer] Writer to encode to
             * @returns Writer
             */
            public static encode(message: muster.app.IOpenChange, writer?: $protobuf.Writer): $protobuf.Writer;

            /**
             * Decodes an OpenChange message from the specified reader or buffer.
             * @param reader Reader or buffer to decode from
             * @param [length] Message length if known beforehand
             * @returns OpenChange
             * @throws {Error} If the payload is not a reader or valid buffer
             * @throws {$protobuf.util.ProtocolError} If required fields are missing
             */
            public static decode(reader: ($protobuf.Reader|Uint8Array), length?: number): muster.app.OpenChange;

            /**
             * Gets the default type url for OpenChange
             * @param [typeUrlPrefix] your custom typeUrlPrefix(default "type.googleapis.com")
             * @returns The default type url
             */
            public static getTypeUrl(typeUrlPrefix?: string): string;
        }

        /** Properties of an OpenGit. */
        interface IOpenGit {

            /** OpenGit diffCommit */
            diffCommit?: (string|null);
        }

        /** Represents an OpenGit. */
        class OpenGit implements IOpenGit {

            /**
             * Constructs a new OpenGit.
             * @param [properties] Properties to set
             */
            constructor(properties?: muster.app.IOpenGit);

            /** OpenGit diffCommit. */
            public diffCommit: string;

            /**
             * Creates a new OpenGit instance using the specified properties.
             * @param [properties] Properties to set
             * @returns OpenGit instance
             */
            public static create(properties?: muster.app.IOpenGit): muster.app.OpenGit;

            /**
             * Encodes the specified OpenGit message. Does not implicitly {@link muster.app.OpenGit.verify|verify} messages.
             * @param message OpenGit message or plain object to encode
             * @param [writer] Writer to encode to
             * @returns Writer
             */
            public static encode(message: muster.app.IOpenGit, writer?: $protobuf.Writer): $protobuf.Writer;

            /**
             * Decodes an OpenGit message from the specified reader or buffer.
             * @param reader Reader or buffer to decode from
             * @param [length] Message length if known beforehand
             * @returns OpenGit
             * @throws {Error} If the payload is not a reader or valid buffer
             * @throws {$protobuf.util.ProtocolError} If required fields are missing
             */
            public static decode(reader: ($protobuf.Reader|Uint8Array), length?: number): muster.app.OpenGit;

            /**
             * Gets the default type url for OpenGit
             * @param [typeUrlPrefix] your custom typeUrlPrefix(default "type.googleapis.com")
             * @returns The default type url
             */
            public static getTypeUrl(typeUrlPrefix?: string): string;
        }

        /** Properties of a SetPushToken. */
        interface ISetPushToken {

            /** SetPushToken kind */
            kind?: (number|null);

            /** SetPushToken token */
            token?: (Uint8Array|null);
        }

        /** Represents a SetPushToken. */
        class SetPushToken implements ISetPushToken {

            /**
             * Constructs a new SetPushToken.
             * @param [properties] Properties to set
             */
            constructor(properties?: muster.app.ISetPushToken);

            /** SetPushToken kind. */
            public kind: number;

            /** SetPushToken token. */
            public token: Uint8Array;

            /**
             * Creates a new SetPushToken instance using the specified properties.
             * @param [properties] Properties to set
             * @returns SetPushToken instance
             */
            public static create(properties?: muster.app.ISetPushToken): muster.app.SetPushToken;

            /**
             * Encodes the specified SetPushToken message. Does not implicitly {@link muster.app.SetPushToken.verify|verify} messages.
             * @param message SetPushToken message or plain object to encode
             * @param [writer] Writer to encode to
             * @returns Writer
             */
            public static encode(message: muster.app.ISetPushToken, writer?: $protobuf.Writer): $protobuf.Writer;

            /**
             * Decodes a SetPushToken message from the specified reader or buffer.
             * @param reader Reader or buffer to decode from
             * @param [length] Message length if known beforehand
             * @returns SetPushToken
             * @throws {Error} If the payload is not a reader or valid buffer
             * @throws {$protobuf.util.ProtocolError} If required fields are missing
             */
            public static decode(reader: ($protobuf.Reader|Uint8Array), length?: number): muster.app.SetPushToken;

            /**
             * Gets the default type url for SetPushToken
             * @param [typeUrlPrefix] your custom typeUrlPrefix(default "type.googleapis.com")
             * @returns The default type url
             */
            public static getTypeUrl(typeUrlPrefix?: string): string;
        }

        /** Properties of a FileGuardAction. */
        interface IFileGuardAction {

            /** FileGuardAction action */
            action?: (muster.app.FileGuardAction.Action|null);

            /** FileGuardAction ruleId */
            ruleId?: (string|null);

            /** FileGuardAction rule */
            rule?: (muster.app.IFileGuardRuleView|null);
        }

        /** Represents a FileGuardAction. */
        class FileGuardAction implements IFileGuardAction {

            /**
             * Constructs a new FileGuardAction.
             * @param [properties] Properties to set
             */
            constructor(properties?: muster.app.IFileGuardAction);

            /** FileGuardAction action. */
            public action: muster.app.FileGuardAction.Action;

            /** FileGuardAction ruleId. */
            public ruleId: string;

            /** FileGuardAction rule. */
            public rule?: (muster.app.IFileGuardRuleView|null);

            /**
             * Creates a new FileGuardAction instance using the specified properties.
             * @param [properties] Properties to set
             * @returns FileGuardAction instance
             */
            public static create(properties?: muster.app.IFileGuardAction): muster.app.FileGuardAction;

            /**
             * Encodes the specified FileGuardAction message. Does not implicitly {@link muster.app.FileGuardAction.verify|verify} messages.
             * @param message FileGuardAction message or plain object to encode
             * @param [writer] Writer to encode to
             * @returns Writer
             */
            public static encode(message: muster.app.IFileGuardAction, writer?: $protobuf.Writer): $protobuf.Writer;

            /**
             * Decodes a FileGuardAction message from the specified reader or buffer.
             * @param reader Reader or buffer to decode from
             * @param [length] Message length if known beforehand
             * @returns FileGuardAction
             * @throws {Error} If the payload is not a reader or valid buffer
             * @throws {$protobuf.util.ProtocolError} If required fields are missing
             */
            public static decode(reader: ($protobuf.Reader|Uint8Array), length?: number): muster.app.FileGuardAction;

            /**
             * Gets the default type url for FileGuardAction
             * @param [typeUrlPrefix] your custom typeUrlPrefix(default "type.googleapis.com")
             * @returns The default type url
             */
            public static getTypeUrl(typeUrlPrefix?: string): string;
        }

        namespace FileGuardAction {

            /** Action enum. */
            enum Action {
                REFRESH = 0,
                INSTALL = 1,
                UNINSTALL = 2,
                EDIT = 3,
                SAVE_RULE = 4,
                CANCEL_EDIT = 5,
                REMOVE = 6,
                APPLY = 7,
                DISCARD = 8,
                OPEN_SETTINGS = 9
            }
        }

        /** Properties of a FileGuardRuleView. */
        interface IFileGuardRuleView {

            /** FileGuardRuleView id */
            id?: (string|null);

            /** FileGuardRuleView path */
            path?: (string|null);

            /** FileGuardRuleView subtree */
            subtree?: (boolean|null);

            /** FileGuardRuleView operations */
            operations?: (string[]|null);

            /** FileGuardRuleView audit */
            audit?: (boolean|null);

            /** FileGuardRuleView allowed */
            allowed?: (string[]|null);

            /** FileGuardRuleView allowPlatformBinaries */
            allowPlatformBinaries?: (boolean|null);

            /** FileGuardRuleView summary */
            summary?: (string|null);

            /** FileGuardRuleView note */
            note?: (string|null);
        }

        /** Represents a FileGuardRuleView. */
        class FileGuardRuleView implements IFileGuardRuleView {

            /**
             * Constructs a new FileGuardRuleView.
             * @param [properties] Properties to set
             */
            constructor(properties?: muster.app.IFileGuardRuleView);

            /** FileGuardRuleView id. */
            public id: string;

            /** FileGuardRuleView path. */
            public path: string;

            /** FileGuardRuleView subtree. */
            public subtree: boolean;

            /** FileGuardRuleView operations. */
            public operations: string[];

            /** FileGuardRuleView audit. */
            public audit: boolean;

            /** FileGuardRuleView allowed. */
            public allowed: string[];

            /** FileGuardRuleView allowPlatformBinaries. */
            public allowPlatformBinaries: boolean;

            /** FileGuardRuleView summary. */
            public summary: string;

            /** FileGuardRuleView note. */
            public note: string;

            /**
             * Creates a new FileGuardRuleView instance using the specified properties.
             * @param [properties] Properties to set
             * @returns FileGuardRuleView instance
             */
            public static create(properties?: muster.app.IFileGuardRuleView): muster.app.FileGuardRuleView;

            /**
             * Encodes the specified FileGuardRuleView message. Does not implicitly {@link muster.app.FileGuardRuleView.verify|verify} messages.
             * @param message FileGuardRuleView message or plain object to encode
             * @param [writer] Writer to encode to
             * @returns Writer
             */
            public static encode(message: muster.app.IFileGuardRuleView, writer?: $protobuf.Writer): $protobuf.Writer;

            /**
             * Decodes a FileGuardRuleView message from the specified reader or buffer.
             * @param reader Reader or buffer to decode from
             * @param [length] Message length if known beforehand
             * @returns FileGuardRuleView
             * @throws {Error} If the payload is not a reader or valid buffer
             * @throws {$protobuf.util.ProtocolError} If required fields are missing
             */
            public static decode(reader: ($protobuf.Reader|Uint8Array), length?: number): muster.app.FileGuardRuleView;

            /**
             * Gets the default type url for FileGuardRuleView
             * @param [typeUrlPrefix] your custom typeUrlPrefix(default "type.googleapis.com")
             * @returns The default type url
             */
            public static getTypeUrl(typeUrlPrefix?: string): string;
        }

        /** Properties of a FileGuardOperationView. */
        interface IFileGuardOperationView {

            /** FileGuardOperationView key */
            key?: (string|null);

            /** FileGuardOperationView label */
            label?: (string|null);

            /** FileGuardOperationView defaultOn */
            defaultOn?: (boolean|null);
        }

        /** Represents a FileGuardOperationView. */
        class FileGuardOperationView implements IFileGuardOperationView {

            /**
             * Constructs a new FileGuardOperationView.
             * @param [properties] Properties to set
             */
            constructor(properties?: muster.app.IFileGuardOperationView);

            /** FileGuardOperationView key. */
            public key: string;

            /** FileGuardOperationView label. */
            public label: string;

            /** FileGuardOperationView defaultOn. */
            public defaultOn: boolean;

            /**
             * Creates a new FileGuardOperationView instance using the specified properties.
             * @param [properties] Properties to set
             * @returns FileGuardOperationView instance
             */
            public static create(properties?: muster.app.IFileGuardOperationView): muster.app.FileGuardOperationView;

            /**
             * Encodes the specified FileGuardOperationView message. Does not implicitly {@link muster.app.FileGuardOperationView.verify|verify} messages.
             * @param message FileGuardOperationView message or plain object to encode
             * @param [writer] Writer to encode to
             * @returns Writer
             */
            public static encode(message: muster.app.IFileGuardOperationView, writer?: $protobuf.Writer): $protobuf.Writer;

            /**
             * Decodes a FileGuardOperationView message from the specified reader or buffer.
             * @param reader Reader or buffer to decode from
             * @param [length] Message length if known beforehand
             * @returns FileGuardOperationView
             * @throws {Error} If the payload is not a reader or valid buffer
             * @throws {$protobuf.util.ProtocolError} If required fields are missing
             */
            public static decode(reader: ($protobuf.Reader|Uint8Array), length?: number): muster.app.FileGuardOperationView;

            /**
             * Gets the default type url for FileGuardOperationView
             * @param [typeUrlPrefix] your custom typeUrlPrefix(default "type.googleapis.com")
             * @returns The default type url
             */
            public static getTypeUrl(typeUrlPrefix?: string): string;
        }

        /** Properties of a FileGuardEventView. */
        interface IFileGuardEventView {

            /** FileGuardEventView time */
            time?: (string|null);

            /** FileGuardEventView path */
            path?: (string|null);

            /** FileGuardEventView operation */
            operation?: (string|null);

            /** FileGuardEventView process */
            process?: (string|null);

            /** FileGuardEventView denied */
            denied?: (boolean|null);

            /** FileGuardEventView rule */
            rule?: (string|null);
        }

        /** Represents a FileGuardEventView. */
        class FileGuardEventView implements IFileGuardEventView {

            /**
             * Constructs a new FileGuardEventView.
             * @param [properties] Properties to set
             */
            constructor(properties?: muster.app.IFileGuardEventView);

            /** FileGuardEventView time. */
            public time: string;

            /** FileGuardEventView path. */
            public path: string;

            /** FileGuardEventView operation. */
            public operation: string;

            /** FileGuardEventView process. */
            public process: string;

            /** FileGuardEventView denied. */
            public denied: boolean;

            /** FileGuardEventView rule. */
            public rule: string;

            /**
             * Creates a new FileGuardEventView instance using the specified properties.
             * @param [properties] Properties to set
             * @returns FileGuardEventView instance
             */
            public static create(properties?: muster.app.IFileGuardEventView): muster.app.FileGuardEventView;

            /**
             * Encodes the specified FileGuardEventView message. Does not implicitly {@link muster.app.FileGuardEventView.verify|verify} messages.
             * @param message FileGuardEventView message or plain object to encode
             * @param [writer] Writer to encode to
             * @returns Writer
             */
            public static encode(message: muster.app.IFileGuardEventView, writer?: $protobuf.Writer): $protobuf.Writer;

            /**
             * Decodes a FileGuardEventView message from the specified reader or buffer.
             * @param reader Reader or buffer to decode from
             * @param [length] Message length if known beforehand
             * @returns FileGuardEventView
             * @throws {Error} If the payload is not a reader or valid buffer
             * @throws {$protobuf.util.ProtocolError} If required fields are missing
             */
            public static decode(reader: ($protobuf.Reader|Uint8Array), length?: number): muster.app.FileGuardEventView;

            /**
             * Gets the default type url for FileGuardEventView
             * @param [typeUrlPrefix] your custom typeUrlPrefix(default "type.googleapis.com")
             * @returns The default type url
             */
            public static getTypeUrl(typeUrlPrefix?: string): string;
        }

        /** Properties of a FileGuardView. */
        interface IFileGuardView {

            /** FileGuardView visible */
            visible?: (boolean|null);

            /** FileGuardView state */
            state?: (muster.app.FileGuardView.State|null);

            /** FileGuardView status */
            status?: (string|null);

            /** FileGuardView detail */
            detail?: (string|null);

            /** FileGuardView busy */
            busy?: (boolean|null);

            /** FileGuardView canInstall */
            canInstall?: (boolean|null);

            /** FileGuardView installLabel */
            installLabel?: (string|null);

            /** FileGuardView canUninstall */
            canUninstall?: (boolean|null);

            /** FileGuardView settingsLabel */
            settingsLabel?: (string|null);

            /** FileGuardView rules */
            rules?: (muster.app.IFileGuardRuleView[]|null);

            /** FileGuardView dirty */
            dirty?: (boolean|null);

            /** FileGuardView canApply */
            canApply?: (boolean|null);

            /** FileGuardView canEdit */
            canEdit?: (boolean|null);

            /** FileGuardView message */
            message?: (string|null);

            /** FileGuardView events */
            events?: (muster.app.IFileGuardEventView[]|null);

            /** FileGuardView operations */
            operations?: (muster.app.IFileGuardOperationView[]|null);

            /** FileGuardView editor */
            editor?: (muster.app.IFileGuardRuleView|null);

            /** FileGuardView editorError */
            editorError?: (string|null);

            /** FileGuardView editorField */
            editorField?: (string|null);

            /** FileGuardView allowedHint */
            allowedHint?: (string|null);
        }

        /** Represents a FileGuardView. */
        class FileGuardView implements IFileGuardView {

            /**
             * Constructs a new FileGuardView.
             * @param [properties] Properties to set
             */
            constructor(properties?: muster.app.IFileGuardView);

            /** FileGuardView visible. */
            public visible: boolean;

            /** FileGuardView state. */
            public state: muster.app.FileGuardView.State;

            /** FileGuardView status. */
            public status: string;

            /** FileGuardView detail. */
            public detail: string;

            /** FileGuardView busy. */
            public busy: boolean;

            /** FileGuardView canInstall. */
            public canInstall: boolean;

            /** FileGuardView installLabel. */
            public installLabel: string;

            /** FileGuardView canUninstall. */
            public canUninstall: boolean;

            /** FileGuardView settingsLabel. */
            public settingsLabel: string;

            /** FileGuardView rules. */
            public rules: muster.app.IFileGuardRuleView[];

            /** FileGuardView dirty. */
            public dirty: boolean;

            /** FileGuardView canApply. */
            public canApply: boolean;

            /** FileGuardView canEdit. */
            public canEdit: boolean;

            /** FileGuardView message. */
            public message: string;

            /** FileGuardView events. */
            public events: muster.app.IFileGuardEventView[];

            /** FileGuardView operations. */
            public operations: muster.app.IFileGuardOperationView[];

            /** FileGuardView editor. */
            public editor?: (muster.app.IFileGuardRuleView|null);

            /** FileGuardView editorError. */
            public editorError: string;

            /** FileGuardView editorField. */
            public editorField: string;

            /** FileGuardView allowedHint. */
            public allowedHint: string;

            /**
             * Creates a new FileGuardView instance using the specified properties.
             * @param [properties] Properties to set
             * @returns FileGuardView instance
             */
            public static create(properties?: muster.app.IFileGuardView): muster.app.FileGuardView;

            /**
             * Encodes the specified FileGuardView message. Does not implicitly {@link muster.app.FileGuardView.verify|verify} messages.
             * @param message FileGuardView message or plain object to encode
             * @param [writer] Writer to encode to
             * @returns Writer
             */
            public static encode(message: muster.app.IFileGuardView, writer?: $protobuf.Writer): $protobuf.Writer;

            /**
             * Decodes a FileGuardView message from the specified reader or buffer.
             * @param reader Reader or buffer to decode from
             * @param [length] Message length if known beforehand
             * @returns FileGuardView
             * @throws {Error} If the payload is not a reader or valid buffer
             * @throws {$protobuf.util.ProtocolError} If required fields are missing
             */
            public static decode(reader: ($protobuf.Reader|Uint8Array), length?: number): muster.app.FileGuardView;

            /**
             * Gets the default type url for FileGuardView
             * @param [typeUrlPrefix] your custom typeUrlPrefix(default "type.googleapis.com")
             * @returns The default type url
             */
            public static getTypeUrl(typeUrlPrefix?: string): string;
        }

        namespace FileGuardView {

            /** State enum. */
            enum State {
                CHECKING = 0,
                UNAVAILABLE = 1,
                NOT_INSTALLED = 2,
                AWAITING_APPROVAL = 3,
                NEEDS_FULL_DISK_ACCESS = 4,
                ACTIVE = 5,
                REBOOT_REQUIRED = 6,
                UNINSTALLING = 7,
                ERROR = 8
            }
        }

        /** Properties of an Effect. */
        interface IEffect {

            /** Effect scanQr */
            scanQr?: (muster.app.IScanQr|null);

            /** Effect authenticate */
            authenticate?: (muster.app.IAuthenticate|null);

            /** Effect notify */
            notify?: (muster.app.INotify|null);

            /** Effect openUrl */
            openUrl?: (muster.app.IOpenUrl|null);

            /** Effect cover */
            cover?: (muster.app.ICover|null);

            /** Effect localAuth */
            localAuth?: (muster.app.ILocalAuth|null);

            /** Effect authorizeDesktopHelper */
            authorizeDesktopHelper?: (muster.app.IAuthorizeDesktopHelper|null);

            /** Effect restartDesktop */
            restartDesktop?: (muster.app.IRestartDesktop|null);

            /** Effect prepareDesktopUpdate */
            prepareDesktopUpdate?: (muster.app.IPrepareDesktopUpdate|null);

            /** Effect finishDesktopUpdate */
            finishDesktopUpdate?: (muster.app.IFinishDesktopUpdate|null);

            /** Effect activateNetwork */
            activateNetwork?: (muster.app.IActivateNetwork|null);

            /** Effect sendDiagnostic */
            sendDiagnostic?: (muster.app.ISendDiagnostic|null);

            /** Effect fileGuard */
            fileGuard?: (muster.app.IFileGuardEffect|null);
        }

        /** Represents an Effect. */
        class Effect implements IEffect {

            /**
             * Constructs a new Effect.
             * @param [properties] Properties to set
             */
            constructor(properties?: muster.app.IEffect);

            /** Effect scanQr. */
            public scanQr?: (muster.app.IScanQr|null);

            /** Effect authenticate. */
            public authenticate?: (muster.app.IAuthenticate|null);

            /** Effect notify. */
            public notify?: (muster.app.INotify|null);

            /** Effect openUrl. */
            public openUrl?: (muster.app.IOpenUrl|null);

            /** Effect cover. */
            public cover?: (muster.app.ICover|null);

            /** Effect localAuth. */
            public localAuth?: (muster.app.ILocalAuth|null);

            /** Effect authorizeDesktopHelper. */
            public authorizeDesktopHelper?: (muster.app.IAuthorizeDesktopHelper|null);

            /** Effect restartDesktop. */
            public restartDesktop?: (muster.app.IRestartDesktop|null);

            /** Effect prepareDesktopUpdate. */
            public prepareDesktopUpdate?: (muster.app.IPrepareDesktopUpdate|null);

            /** Effect finishDesktopUpdate. */
            public finishDesktopUpdate?: (muster.app.IFinishDesktopUpdate|null);

            /** Effect activateNetwork. */
            public activateNetwork?: (muster.app.IActivateNetwork|null);

            /** Effect sendDiagnostic. */
            public sendDiagnostic?: (muster.app.ISendDiagnostic|null);

            /** Effect fileGuard. */
            public fileGuard?: (muster.app.IFileGuardEffect|null);

            /** Effect ef. */
            public ef?: ("scanQr"|"authenticate"|"notify"|"openUrl"|"cover"|"localAuth"|"authorizeDesktopHelper"|"restartDesktop"|"prepareDesktopUpdate"|"finishDesktopUpdate"|"activateNetwork"|"sendDiagnostic"|"fileGuard");

            /**
             * Creates a new Effect instance using the specified properties.
             * @param [properties] Properties to set
             * @returns Effect instance
             */
            public static create(properties?: muster.app.IEffect): muster.app.Effect;

            /**
             * Encodes the specified Effect message. Does not implicitly {@link muster.app.Effect.verify|verify} messages.
             * @param message Effect message or plain object to encode
             * @param [writer] Writer to encode to
             * @returns Writer
             */
            public static encode(message: muster.app.IEffect, writer?: $protobuf.Writer): $protobuf.Writer;

            /**
             * Decodes an Effect message from the specified reader or buffer.
             * @param reader Reader or buffer to decode from
             * @param [length] Message length if known beforehand
             * @returns Effect
             * @throws {Error} If the payload is not a reader or valid buffer
             * @throws {$protobuf.util.ProtocolError} If required fields are missing
             */
            public static decode(reader: ($protobuf.Reader|Uint8Array), length?: number): muster.app.Effect;

            /**
             * Gets the default type url for Effect
             * @param [typeUrlPrefix] your custom typeUrlPrefix(default "type.googleapis.com")
             * @returns The default type url
             */
            public static getTypeUrl(typeUrlPrefix?: string): string;
        }

        /** Properties of a FileGuardEffect. */
        interface IFileGuardEffect {

            /** FileGuardEffect action */
            action?: (muster.app.FileGuardEffect.Action|null);

            /** FileGuardEffect rules */
            rules?: (Uint8Array|null);
        }

        /** Represents a FileGuardEffect. */
        class FileGuardEffect implements IFileGuardEffect {

            /**
             * Constructs a new FileGuardEffect.
             * @param [properties] Properties to set
             */
            constructor(properties?: muster.app.IFileGuardEffect);

            /** FileGuardEffect action. */
            public action: muster.app.FileGuardEffect.Action;

            /** FileGuardEffect rules. */
            public rules: Uint8Array;

            /**
             * Creates a new FileGuardEffect instance using the specified properties.
             * @param [properties] Properties to set
             * @returns FileGuardEffect instance
             */
            public static create(properties?: muster.app.IFileGuardEffect): muster.app.FileGuardEffect;

            /**
             * Encodes the specified FileGuardEffect message. Does not implicitly {@link muster.app.FileGuardEffect.verify|verify} messages.
             * @param message FileGuardEffect message or plain object to encode
             * @param [writer] Writer to encode to
             * @returns Writer
             */
            public static encode(message: muster.app.IFileGuardEffect, writer?: $protobuf.Writer): $protobuf.Writer;

            /**
             * Decodes a FileGuardEffect message from the specified reader or buffer.
             * @param reader Reader or buffer to decode from
             * @param [length] Message length if known beforehand
             * @returns FileGuardEffect
             * @throws {Error} If the payload is not a reader or valid buffer
             * @throws {$protobuf.util.ProtocolError} If required fields are missing
             */
            public static decode(reader: ($protobuf.Reader|Uint8Array), length?: number): muster.app.FileGuardEffect;

            /**
             * Gets the default type url for FileGuardEffect
             * @param [typeUrlPrefix] your custom typeUrlPrefix(default "type.googleapis.com")
             * @returns The default type url
             */
            public static getTypeUrl(typeUrlPrefix?: string): string;
        }

        namespace FileGuardEffect {

            /** Action enum. */
            enum Action {
                STATUS = 0,
                ACTIVATE = 1,
                DEACTIVATE = 2,
                APPLY = 3
            }
        }

        /** Properties of a FileGuardFacts. */
        interface IFileGuardFacts {

            /** FileGuardFacts embedded */
            embedded?: (boolean|null);

            /** FileGuardFacts bundleVersion */
            bundleVersion?: (string|null);

            /** FileGuardFacts propertiesKnown */
            propertiesKnown?: (boolean|null);

            /** FileGuardFacts installed */
            installed?: (muster.app.FileGuardFacts.IInstalled[]|null);

            /** FileGuardFacts outcome */
            outcome?: (muster.app.FileGuardFacts.Outcome|null);

            /** FileGuardFacts errorCode */
            errorCode?: (number|Long|null);

            /** FileGuardFacts error */
            error?: (string|null);

            /** FileGuardFacts reachable */
            reachable?: (boolean|null);

            /** FileGuardFacts status */
            status?: (Uint8Array|null);

            /** FileGuardFacts applied */
            applied?: (boolean|null);

            /** FileGuardFacts osMajor */
            osMajor?: (number|null);
        }

        /** Represents a FileGuardFacts. */
        class FileGuardFacts implements IFileGuardFacts {

            /**
             * Constructs a new FileGuardFacts.
             * @param [properties] Properties to set
             */
            constructor(properties?: muster.app.IFileGuardFacts);

            /** FileGuardFacts embedded. */
            public embedded: boolean;

            /** FileGuardFacts bundleVersion. */
            public bundleVersion: string;

            /** FileGuardFacts propertiesKnown. */
            public propertiesKnown: boolean;

            /** FileGuardFacts installed. */
            public installed: muster.app.FileGuardFacts.IInstalled[];

            /** FileGuardFacts outcome. */
            public outcome: muster.app.FileGuardFacts.Outcome;

            /** FileGuardFacts errorCode. */
            public errorCode: (number|Long);

            /** FileGuardFacts error. */
            public error: string;

            /** FileGuardFacts reachable. */
            public reachable: boolean;

            /** FileGuardFacts status. */
            public status: Uint8Array;

            /** FileGuardFacts applied. */
            public applied: boolean;

            /** FileGuardFacts osMajor. */
            public osMajor: number;

            /**
             * Creates a new FileGuardFacts instance using the specified properties.
             * @param [properties] Properties to set
             * @returns FileGuardFacts instance
             */
            public static create(properties?: muster.app.IFileGuardFacts): muster.app.FileGuardFacts;

            /**
             * Encodes the specified FileGuardFacts message. Does not implicitly {@link muster.app.FileGuardFacts.verify|verify} messages.
             * @param message FileGuardFacts message or plain object to encode
             * @param [writer] Writer to encode to
             * @returns Writer
             */
            public static encode(message: muster.app.IFileGuardFacts, writer?: $protobuf.Writer): $protobuf.Writer;

            /**
             * Decodes a FileGuardFacts message from the specified reader or buffer.
             * @param reader Reader or buffer to decode from
             * @param [length] Message length if known beforehand
             * @returns FileGuardFacts
             * @throws {Error} If the payload is not a reader or valid buffer
             * @throws {$protobuf.util.ProtocolError} If required fields are missing
             */
            public static decode(reader: ($protobuf.Reader|Uint8Array), length?: number): muster.app.FileGuardFacts;

            /**
             * Gets the default type url for FileGuardFacts
             * @param [typeUrlPrefix] your custom typeUrlPrefix(default "type.googleapis.com")
             * @returns The default type url
             */
            public static getTypeUrl(typeUrlPrefix?: string): string;
        }

        namespace FileGuardFacts {

            /** Properties of an Installed. */
            interface IInstalled {

                /** Installed version */
                version?: (string|null);

                /** Installed enabled */
                enabled?: (boolean|null);

                /** Installed awaitingApproval */
                awaitingApproval?: (boolean|null);

                /** Installed uninstalling */
                uninstalling?: (boolean|null);
            }

            /** Represents an Installed. */
            class Installed implements IInstalled {

                /**
                 * Constructs a new Installed.
                 * @param [properties] Properties to set
                 */
                constructor(properties?: muster.app.FileGuardFacts.IInstalled);

                /** Installed version. */
                public version: string;

                /** Installed enabled. */
                public enabled: boolean;

                /** Installed awaitingApproval. */
                public awaitingApproval: boolean;

                /** Installed uninstalling. */
                public uninstalling: boolean;

                /**
                 * Creates a new Installed instance using the specified properties.
                 * @param [properties] Properties to set
                 * @returns Installed instance
                 */
                public static create(properties?: muster.app.FileGuardFacts.IInstalled): muster.app.FileGuardFacts.Installed;

                /**
                 * Encodes the specified Installed message. Does not implicitly {@link muster.app.FileGuardFacts.Installed.verify|verify} messages.
                 * @param message Installed message or plain object to encode
                 * @param [writer] Writer to encode to
                 * @returns Writer
                 */
                public static encode(message: muster.app.FileGuardFacts.IInstalled, writer?: $protobuf.Writer): $protobuf.Writer;

                /**
                 * Decodes an Installed message from the specified reader or buffer.
                 * @param reader Reader or buffer to decode from
                 * @param [length] Message length if known beforehand
                 * @returns Installed
                 * @throws {Error} If the payload is not a reader or valid buffer
                 * @throws {$protobuf.util.ProtocolError} If required fields are missing
                 */
                public static decode(reader: ($protobuf.Reader|Uint8Array), length?: number): muster.app.FileGuardFacts.Installed;

                /**
                 * Gets the default type url for Installed
                 * @param [typeUrlPrefix] your custom typeUrlPrefix(default "type.googleapis.com")
                 * @returns The default type url
                 */
                public static getTypeUrl(typeUrlPrefix?: string): string;
            }

            /** Outcome enum. */
            enum Outcome {
                NONE = 0,
                COMPLETED = 1,
                AFTER_REBOOT = 2,
                NEEDS_APPROVAL = 3,
                FAILED = 4
            }
        }

        /** Properties of a SendDiagnostic. */
        interface ISendDiagnostic {

            /** SendDiagnostic json */
            json?: (Uint8Array|null);
        }

        /** Represents a SendDiagnostic. */
        class SendDiagnostic implements ISendDiagnostic {

            /**
             * Constructs a new SendDiagnostic.
             * @param [properties] Properties to set
             */
            constructor(properties?: muster.app.ISendDiagnostic);

            /** SendDiagnostic json. */
            public json: Uint8Array;

            /**
             * Creates a new SendDiagnostic instance using the specified properties.
             * @param [properties] Properties to set
             * @returns SendDiagnostic instance
             */
            public static create(properties?: muster.app.ISendDiagnostic): muster.app.SendDiagnostic;

            /**
             * Encodes the specified SendDiagnostic message. Does not implicitly {@link muster.app.SendDiagnostic.verify|verify} messages.
             * @param message SendDiagnostic message or plain object to encode
             * @param [writer] Writer to encode to
             * @returns Writer
             */
            public static encode(message: muster.app.ISendDiagnostic, writer?: $protobuf.Writer): $protobuf.Writer;

            /**
             * Decodes a SendDiagnostic message from the specified reader or buffer.
             * @param reader Reader or buffer to decode from
             * @param [length] Message length if known beforehand
             * @returns SendDiagnostic
             * @throws {Error} If the payload is not a reader or valid buffer
             * @throws {$protobuf.util.ProtocolError} If required fields are missing
             */
            public static decode(reader: ($protobuf.Reader|Uint8Array), length?: number): muster.app.SendDiagnostic;

            /**
             * Gets the default type url for SendDiagnostic
             * @param [typeUrlPrefix] your custom typeUrlPrefix(default "type.googleapis.com")
             * @returns The default type url
             */
            public static getTypeUrl(typeUrlPrefix?: string): string;
        }

        /** Properties of a Cover. */
        interface ICover {

            /** Cover on */
            on?: (boolean|null);
        }

        /** Represents a Cover. */
        class Cover implements ICover {

            /**
             * Constructs a new Cover.
             * @param [properties] Properties to set
             */
            constructor(properties?: muster.app.ICover);

            /** Cover on. */
            public on: boolean;

            /**
             * Creates a new Cover instance using the specified properties.
             * @param [properties] Properties to set
             * @returns Cover instance
             */
            public static create(properties?: muster.app.ICover): muster.app.Cover;

            /**
             * Encodes the specified Cover message. Does not implicitly {@link muster.app.Cover.verify|verify} messages.
             * @param message Cover message or plain object to encode
             * @param [writer] Writer to encode to
             * @returns Writer
             */
            public static encode(message: muster.app.ICover, writer?: $protobuf.Writer): $protobuf.Writer;

            /**
             * Decodes a Cover message from the specified reader or buffer.
             * @param reader Reader or buffer to decode from
             * @param [length] Message length if known beforehand
             * @returns Cover
             * @throws {Error} If the payload is not a reader or valid buffer
             * @throws {$protobuf.util.ProtocolError} If required fields are missing
             */
            public static decode(reader: ($protobuf.Reader|Uint8Array), length?: number): muster.app.Cover;

            /**
             * Gets the default type url for Cover
             * @param [typeUrlPrefix] your custom typeUrlPrefix(default "type.googleapis.com")
             * @returns The default type url
             */
            public static getTypeUrl(typeUrlPrefix?: string): string;
        }

        /** Properties of a LocalAuth. */
        interface ILocalAuth {

            /** LocalAuth reason */
            reason?: (string|null);
        }

        /** Represents a LocalAuth. */
        class LocalAuth implements ILocalAuth {

            /**
             * Constructs a new LocalAuth.
             * @param [properties] Properties to set
             */
            constructor(properties?: muster.app.ILocalAuth);

            /** LocalAuth reason. */
            public reason: string;

            /**
             * Creates a new LocalAuth instance using the specified properties.
             * @param [properties] Properties to set
             * @returns LocalAuth instance
             */
            public static create(properties?: muster.app.ILocalAuth): muster.app.LocalAuth;

            /**
             * Encodes the specified LocalAuth message. Does not implicitly {@link muster.app.LocalAuth.verify|verify} messages.
             * @param message LocalAuth message or plain object to encode
             * @param [writer] Writer to encode to
             * @returns Writer
             */
            public static encode(message: muster.app.ILocalAuth, writer?: $protobuf.Writer): $protobuf.Writer;

            /**
             * Decodes a LocalAuth message from the specified reader or buffer.
             * @param reader Reader or buffer to decode from
             * @param [length] Message length if known beforehand
             * @returns LocalAuth
             * @throws {Error} If the payload is not a reader or valid buffer
             * @throws {$protobuf.util.ProtocolError} If required fields are missing
             */
            public static decode(reader: ($protobuf.Reader|Uint8Array), length?: number): muster.app.LocalAuth;

            /**
             * Gets the default type url for LocalAuth
             * @param [typeUrlPrefix] your custom typeUrlPrefix(default "type.googleapis.com")
             * @returns The default type url
             */
            public static getTypeUrl(typeUrlPrefix?: string): string;
        }

        /** Properties of a PrepareDesktopUpdate. */
        interface IPrepareDesktopUpdate {
        }

        /** Represents a PrepareDesktopUpdate. */
        class PrepareDesktopUpdate implements IPrepareDesktopUpdate {

            /**
             * Constructs a new PrepareDesktopUpdate.
             * @param [properties] Properties to set
             */
            constructor(properties?: muster.app.IPrepareDesktopUpdate);

            /**
             * Creates a new PrepareDesktopUpdate instance using the specified properties.
             * @param [properties] Properties to set
             * @returns PrepareDesktopUpdate instance
             */
            public static create(properties?: muster.app.IPrepareDesktopUpdate): muster.app.PrepareDesktopUpdate;

            /**
             * Encodes the specified PrepareDesktopUpdate message. Does not implicitly {@link muster.app.PrepareDesktopUpdate.verify|verify} messages.
             * @param message PrepareDesktopUpdate message or plain object to encode
             * @param [writer] Writer to encode to
             * @returns Writer
             */
            public static encode(message: muster.app.IPrepareDesktopUpdate, writer?: $protobuf.Writer): $protobuf.Writer;

            /**
             * Decodes a PrepareDesktopUpdate message from the specified reader or buffer.
             * @param reader Reader or buffer to decode from
             * @param [length] Message length if known beforehand
             * @returns PrepareDesktopUpdate
             * @throws {Error} If the payload is not a reader or valid buffer
             * @throws {$protobuf.util.ProtocolError} If required fields are missing
             */
            public static decode(reader: ($protobuf.Reader|Uint8Array), length?: number): muster.app.PrepareDesktopUpdate;

            /**
             * Gets the default type url for PrepareDesktopUpdate
             * @param [typeUrlPrefix] your custom typeUrlPrefix(default "type.googleapis.com")
             * @returns The default type url
             */
            public static getTypeUrl(typeUrlPrefix?: string): string;
        }

        /** Properties of an ActivateNetwork. */
        interface IActivateNetwork {

            /** ActivateNetwork address */
            address?: (string|null);

            /** ActivateNetwork port */
            port?: (number|null);

            /** ActivateNetwork timeoutMs */
            timeoutMs?: (number|null);
        }

        /** Represents an ActivateNetwork. */
        class ActivateNetwork implements IActivateNetwork {

            /**
             * Constructs a new ActivateNetwork.
             * @param [properties] Properties to set
             */
            constructor(properties?: muster.app.IActivateNetwork);

            /** ActivateNetwork address. */
            public address: string;

            /** ActivateNetwork port. */
            public port: number;

            /** ActivateNetwork timeoutMs. */
            public timeoutMs: number;

            /**
             * Creates a new ActivateNetwork instance using the specified properties.
             * @param [properties] Properties to set
             * @returns ActivateNetwork instance
             */
            public static create(properties?: muster.app.IActivateNetwork): muster.app.ActivateNetwork;

            /**
             * Encodes the specified ActivateNetwork message. Does not implicitly {@link muster.app.ActivateNetwork.verify|verify} messages.
             * @param message ActivateNetwork message or plain object to encode
             * @param [writer] Writer to encode to
             * @returns Writer
             */
            public static encode(message: muster.app.IActivateNetwork, writer?: $protobuf.Writer): $protobuf.Writer;

            /**
             * Decodes an ActivateNetwork message from the specified reader or buffer.
             * @param reader Reader or buffer to decode from
             * @param [length] Message length if known beforehand
             * @returns ActivateNetwork
             * @throws {Error} If the payload is not a reader or valid buffer
             * @throws {$protobuf.util.ProtocolError} If required fields are missing
             */
            public static decode(reader: ($protobuf.Reader|Uint8Array), length?: number): muster.app.ActivateNetwork;

            /**
             * Gets the default type url for ActivateNetwork
             * @param [typeUrlPrefix] your custom typeUrlPrefix(default "type.googleapis.com")
             * @returns The default type url
             */
            public static getTypeUrl(typeUrlPrefix?: string): string;
        }

        /** Properties of a FinishDesktopUpdate. */
        interface IFinishDesktopUpdate {

            /** FinishDesktopUpdate exit */
            exit?: (boolean|null);
        }

        /** Represents a FinishDesktopUpdate. */
        class FinishDesktopUpdate implements IFinishDesktopUpdate {

            /**
             * Constructs a new FinishDesktopUpdate.
             * @param [properties] Properties to set
             */
            constructor(properties?: muster.app.IFinishDesktopUpdate);

            /** FinishDesktopUpdate exit. */
            public exit: boolean;

            /**
             * Creates a new FinishDesktopUpdate instance using the specified properties.
             * @param [properties] Properties to set
             * @returns FinishDesktopUpdate instance
             */
            public static create(properties?: muster.app.IFinishDesktopUpdate): muster.app.FinishDesktopUpdate;

            /**
             * Encodes the specified FinishDesktopUpdate message. Does not implicitly {@link muster.app.FinishDesktopUpdate.verify|verify} messages.
             * @param message FinishDesktopUpdate message or plain object to encode
             * @param [writer] Writer to encode to
             * @returns Writer
             */
            public static encode(message: muster.app.IFinishDesktopUpdate, writer?: $protobuf.Writer): $protobuf.Writer;

            /**
             * Decodes a FinishDesktopUpdate message from the specified reader or buffer.
             * @param reader Reader or buffer to decode from
             * @param [length] Message length if known beforehand
             * @returns FinishDesktopUpdate
             * @throws {Error} If the payload is not a reader or valid buffer
             * @throws {$protobuf.util.ProtocolError} If required fields are missing
             */
            public static decode(reader: ($protobuf.Reader|Uint8Array), length?: number): muster.app.FinishDesktopUpdate;

            /**
             * Gets the default type url for FinishDesktopUpdate
             * @param [typeUrlPrefix] your custom typeUrlPrefix(default "type.googleapis.com")
             * @returns The default type url
             */
            public static getTypeUrl(typeUrlPrefix?: string): string;
        }

        /** Properties of a RestartDesktop. */
        interface IRestartDesktop {
        }

        /** Represents a RestartDesktop. */
        class RestartDesktop implements IRestartDesktop {

            /**
             * Constructs a new RestartDesktop.
             * @param [properties] Properties to set
             */
            constructor(properties?: muster.app.IRestartDesktop);

            /**
             * Creates a new RestartDesktop instance using the specified properties.
             * @param [properties] Properties to set
             * @returns RestartDesktop instance
             */
            public static create(properties?: muster.app.IRestartDesktop): muster.app.RestartDesktop;

            /**
             * Encodes the specified RestartDesktop message. Does not implicitly {@link muster.app.RestartDesktop.verify|verify} messages.
             * @param message RestartDesktop message or plain object to encode
             * @param [writer] Writer to encode to
             * @returns Writer
             */
            public static encode(message: muster.app.IRestartDesktop, writer?: $protobuf.Writer): $protobuf.Writer;

            /**
             * Decodes a RestartDesktop message from the specified reader or buffer.
             * @param reader Reader or buffer to decode from
             * @param [length] Message length if known beforehand
             * @returns RestartDesktop
             * @throws {Error} If the payload is not a reader or valid buffer
             * @throws {$protobuf.util.ProtocolError} If required fields are missing
             */
            public static decode(reader: ($protobuf.Reader|Uint8Array), length?: number): muster.app.RestartDesktop;

            /**
             * Gets the default type url for RestartDesktop
             * @param [typeUrlPrefix] your custom typeUrlPrefix(default "type.googleapis.com")
             * @returns The default type url
             */
            public static getTypeUrl(typeUrlPrefix?: string): string;
        }

        /** Properties of an AuthorizeDesktopHelper. */
        interface IAuthorizeDesktopHelper {
        }

        /** Represents an AuthorizeDesktopHelper. */
        class AuthorizeDesktopHelper implements IAuthorizeDesktopHelper {

            /**
             * Constructs a new AuthorizeDesktopHelper.
             * @param [properties] Properties to set
             */
            constructor(properties?: muster.app.IAuthorizeDesktopHelper);

            /**
             * Creates a new AuthorizeDesktopHelper instance using the specified properties.
             * @param [properties] Properties to set
             * @returns AuthorizeDesktopHelper instance
             */
            public static create(properties?: muster.app.IAuthorizeDesktopHelper): muster.app.AuthorizeDesktopHelper;

            /**
             * Encodes the specified AuthorizeDesktopHelper message. Does not implicitly {@link muster.app.AuthorizeDesktopHelper.verify|verify} messages.
             * @param message AuthorizeDesktopHelper message or plain object to encode
             * @param [writer] Writer to encode to
             * @returns Writer
             */
            public static encode(message: muster.app.IAuthorizeDesktopHelper, writer?: $protobuf.Writer): $protobuf.Writer;

            /**
             * Decodes an AuthorizeDesktopHelper message from the specified reader or buffer.
             * @param reader Reader or buffer to decode from
             * @param [length] Message length if known beforehand
             * @returns AuthorizeDesktopHelper
             * @throws {Error} If the payload is not a reader or valid buffer
             * @throws {$protobuf.util.ProtocolError} If required fields are missing
             */
            public static decode(reader: ($protobuf.Reader|Uint8Array), length?: number): muster.app.AuthorizeDesktopHelper;

            /**
             * Gets the default type url for AuthorizeDesktopHelper
             * @param [typeUrlPrefix] your custom typeUrlPrefix(default "type.googleapis.com")
             * @returns The default type url
             */
            public static getTypeUrl(typeUrlPrefix?: string): string;
        }

        /** Properties of a ScanQr. */
        interface IScanQr {
        }

        /** Represents a ScanQr. */
        class ScanQr implements IScanQr {

            /**
             * Constructs a new ScanQr.
             * @param [properties] Properties to set
             */
            constructor(properties?: muster.app.IScanQr);

            /**
             * Creates a new ScanQr instance using the specified properties.
             * @param [properties] Properties to set
             * @returns ScanQr instance
             */
            public static create(properties?: muster.app.IScanQr): muster.app.ScanQr;

            /**
             * Encodes the specified ScanQr message. Does not implicitly {@link muster.app.ScanQr.verify|verify} messages.
             * @param message ScanQr message or plain object to encode
             * @param [writer] Writer to encode to
             * @returns Writer
             */
            public static encode(message: muster.app.IScanQr, writer?: $protobuf.Writer): $protobuf.Writer;

            /**
             * Decodes a ScanQr message from the specified reader or buffer.
             * @param reader Reader or buffer to decode from
             * @param [length] Message length if known beforehand
             * @returns ScanQr
             * @throws {Error} If the payload is not a reader or valid buffer
             * @throws {$protobuf.util.ProtocolError} If required fields are missing
             */
            public static decode(reader: ($protobuf.Reader|Uint8Array), length?: number): muster.app.ScanQr;

            /**
             * Gets the default type url for ScanQr
             * @param [typeUrlPrefix] your custom typeUrlPrefix(default "type.googleapis.com")
             * @returns The default type url
             */
            public static getTypeUrl(typeUrlPrefix?: string): string;
        }

        /** Properties of an Authenticate. */
        interface IAuthenticate {

            /** Authenticate reason */
            reason?: (string|null);

            /** Authenticate message */
            message?: (Uint8Array|null);
        }

        /** Represents an Authenticate. */
        class Authenticate implements IAuthenticate {

            /**
             * Constructs a new Authenticate.
             * @param [properties] Properties to set
             */
            constructor(properties?: muster.app.IAuthenticate);

            /** Authenticate reason. */
            public reason: string;

            /** Authenticate message. */
            public message: Uint8Array;

            /**
             * Creates a new Authenticate instance using the specified properties.
             * @param [properties] Properties to set
             * @returns Authenticate instance
             */
            public static create(properties?: muster.app.IAuthenticate): muster.app.Authenticate;

            /**
             * Encodes the specified Authenticate message. Does not implicitly {@link muster.app.Authenticate.verify|verify} messages.
             * @param message Authenticate message or plain object to encode
             * @param [writer] Writer to encode to
             * @returns Writer
             */
            public static encode(message: muster.app.IAuthenticate, writer?: $protobuf.Writer): $protobuf.Writer;

            /**
             * Decodes an Authenticate message from the specified reader or buffer.
             * @param reader Reader or buffer to decode from
             * @param [length] Message length if known beforehand
             * @returns Authenticate
             * @throws {Error} If the payload is not a reader or valid buffer
             * @throws {$protobuf.util.ProtocolError} If required fields are missing
             */
            public static decode(reader: ($protobuf.Reader|Uint8Array), length?: number): muster.app.Authenticate;

            /**
             * Gets the default type url for Authenticate
             * @param [typeUrlPrefix] your custom typeUrlPrefix(default "type.googleapis.com")
             * @returns The default type url
             */
            public static getTypeUrl(typeUrlPrefix?: string): string;
        }

        /** Properties of a Notify. */
        interface INotify {

            /** Notify title */
            title?: (string|null);

            /** Notify body */
            body?: (string|null);

            /** Notify session */
            session?: (string|null);
        }

        /** Represents a Notify. */
        class Notify implements INotify {

            /**
             * Constructs a new Notify.
             * @param [properties] Properties to set
             */
            constructor(properties?: muster.app.INotify);

            /** Notify title. */
            public title: string;

            /** Notify body. */
            public body: string;

            /** Notify session. */
            public session: string;

            /**
             * Creates a new Notify instance using the specified properties.
             * @param [properties] Properties to set
             * @returns Notify instance
             */
            public static create(properties?: muster.app.INotify): muster.app.Notify;

            /**
             * Encodes the specified Notify message. Does not implicitly {@link muster.app.Notify.verify|verify} messages.
             * @param message Notify message or plain object to encode
             * @param [writer] Writer to encode to
             * @returns Writer
             */
            public static encode(message: muster.app.INotify, writer?: $protobuf.Writer): $protobuf.Writer;

            /**
             * Decodes a Notify message from the specified reader or buffer.
             * @param reader Reader or buffer to decode from
             * @param [length] Message length if known beforehand
             * @returns Notify
             * @throws {Error} If the payload is not a reader or valid buffer
             * @throws {$protobuf.util.ProtocolError} If required fields are missing
             */
            public static decode(reader: ($protobuf.Reader|Uint8Array), length?: number): muster.app.Notify;

            /**
             * Gets the default type url for Notify
             * @param [typeUrlPrefix] your custom typeUrlPrefix(default "type.googleapis.com")
             * @returns The default type url
             */
            public static getTypeUrl(typeUrlPrefix?: string): string;
        }

        /** Properties of an OpenUrl. */
        interface IOpenUrl {

            /** OpenUrl url */
            url?: (string|null);
        }

        /** Represents an OpenUrl. */
        class OpenUrl implements IOpenUrl {

            /**
             * Constructs a new OpenUrl.
             * @param [properties] Properties to set
             */
            constructor(properties?: muster.app.IOpenUrl);

            /** OpenUrl url. */
            public url: string;

            /**
             * Creates a new OpenUrl instance using the specified properties.
             * @param [properties] Properties to set
             * @returns OpenUrl instance
             */
            public static create(properties?: muster.app.IOpenUrl): muster.app.OpenUrl;

            /**
             * Encodes the specified OpenUrl message. Does not implicitly {@link muster.app.OpenUrl.verify|verify} messages.
             * @param message OpenUrl message or plain object to encode
             * @param [writer] Writer to encode to
             * @returns Writer
             */
            public static encode(message: muster.app.IOpenUrl, writer?: $protobuf.Writer): $protobuf.Writer;

            /**
             * Decodes an OpenUrl message from the specified reader or buffer.
             * @param reader Reader or buffer to decode from
             * @param [length] Message length if known beforehand
             * @returns OpenUrl
             * @throws {Error} If the payload is not a reader or valid buffer
             * @throws {$protobuf.util.ProtocolError} If required fields are missing
             */
            public static decode(reader: ($protobuf.Reader|Uint8Array), length?: number): muster.app.OpenUrl;

            /**
             * Gets the default type url for OpenUrl
             * @param [typeUrlPrefix] your custom typeUrlPrefix(default "type.googleapis.com")
             * @returns The default type url
             */
            public static getTypeUrl(typeUrlPrefix?: string): string;
        }

        /** Properties of an EffectResult. */
        interface IEffectResult {

            /** EffectResult ok */
            ok?: (boolean|null);

            /** EffectResult error */
            error?: (string|null);

            /** EffectResult data */
            data?: (Uint8Array|null);

            /** EffectResult text */
            text?: (string|null);
        }

        /** Represents an EffectResult. */
        class EffectResult implements IEffectResult {

            /**
             * Constructs a new EffectResult.
             * @param [properties] Properties to set
             */
            constructor(properties?: muster.app.IEffectResult);

            /** EffectResult ok. */
            public ok: boolean;

            /** EffectResult error. */
            public error: string;

            /** EffectResult data. */
            public data: Uint8Array;

            /** EffectResult text. */
            public text: string;

            /**
             * Creates a new EffectResult instance using the specified properties.
             * @param [properties] Properties to set
             * @returns EffectResult instance
             */
            public static create(properties?: muster.app.IEffectResult): muster.app.EffectResult;

            /**
             * Encodes the specified EffectResult message. Does not implicitly {@link muster.app.EffectResult.verify|verify} messages.
             * @param message EffectResult message or plain object to encode
             * @param [writer] Writer to encode to
             * @returns Writer
             */
            public static encode(message: muster.app.IEffectResult, writer?: $protobuf.Writer): $protobuf.Writer;

            /**
             * Decodes an EffectResult message from the specified reader or buffer.
             * @param reader Reader or buffer to decode from
             * @param [length] Message length if known beforehand
             * @returns EffectResult
             * @throws {Error} If the payload is not a reader or valid buffer
             * @throws {$protobuf.util.ProtocolError} If required fields are missing
             */
            public static decode(reader: ($protobuf.Reader|Uint8Array), length?: number): muster.app.EffectResult;

            /**
             * Gets the default type url for EffectResult
             * @param [typeUrlPrefix] your custom typeUrlPrefix(default "type.googleapis.com")
             * @returns The default type url
             */
            public static getTypeUrl(typeUrlPrefix?: string): string;
        }

        /** Lifecycle enum. */
        enum Lifecycle {
            FOREGROUND = 0,
            BACKGROUND = 1,
            NETWORK_CHANGED = 2,
            TERMINATING = 3
        }

        /** Screen enum. */
        enum Screen {
            ONBOARDING = 0,
            HOME = 1,
            INVITE = 2,
            JOIN = 3,
            DEVICE = 4,
            AGENTS = 5,
            CHAT = 6,
            TERMINALS = 7,
            TERMINAL = 8,
            SETTINGS = 9,
            FILES = 10,
            FILE = 11,
            GIT = 12,
            BROWSER = 13,
            DESKTOP_CHATS = 14,
            MULTICA = 15,
            REMOTE = 16
        }

        /** Properties of a RemoteDevice. */
        interface IRemoteDevice {

            /** RemoteDevice deviceId */
            deviceId?: (string|null);

            /** RemoteDevice name */
            name?: (string|null);

            /** RemoteDevice connected */
            connected?: (boolean|null);
        }

        /** Represents a RemoteDevice. */
        class RemoteDevice implements IRemoteDevice {

            /**
             * Constructs a new RemoteDevice.
             * @param [properties] Properties to set
             */
            constructor(properties?: muster.app.IRemoteDevice);

            /** RemoteDevice deviceId. */
            public deviceId: string;

            /** RemoteDevice name. */
            public name: string;

            /** RemoteDevice connected. */
            public connected: boolean;

            /**
             * Creates a new RemoteDevice instance using the specified properties.
             * @param [properties] Properties to set
             * @returns RemoteDevice instance
             */
            public static create(properties?: muster.app.IRemoteDevice): muster.app.RemoteDevice;

            /**
             * Encodes the specified RemoteDevice message. Does not implicitly {@link muster.app.RemoteDevice.verify|verify} messages.
             * @param message RemoteDevice message or plain object to encode
             * @param [writer] Writer to encode to
             * @returns Writer
             */
            public static encode(message: muster.app.IRemoteDevice, writer?: $protobuf.Writer): $protobuf.Writer;

            /**
             * Decodes a RemoteDevice message from the specified reader or buffer.
             * @param reader Reader or buffer to decode from
             * @param [length] Message length if known beforehand
             * @returns RemoteDevice
             * @throws {Error} If the payload is not a reader or valid buffer
             * @throws {$protobuf.util.ProtocolError} If required fields are missing
             */
            public static decode(reader: ($protobuf.Reader|Uint8Array), length?: number): muster.app.RemoteDevice;

            /**
             * Gets the default type url for RemoteDevice
             * @param [typeUrlPrefix] your custom typeUrlPrefix(default "type.googleapis.com")
             * @returns The default type url
             */
            public static getTypeUrl(typeUrlPrefix?: string): string;
        }

        /** Properties of a RemoteWorkspaceView. */
        interface IRemoteWorkspaceView {

            /** RemoteWorkspaceView devices */
            devices?: (muster.app.IRemoteDevice[]|null);

            /** RemoteWorkspaceView selectedDevice */
            selectedDevice?: (string|null);

            /** RemoteWorkspaceView canConnect */
            canConnect?: (boolean|null);

            /** RemoteWorkspaceView sessionOpen */
            sessionOpen?: (boolean|null);

            /** RemoteWorkspaceView status */
            status?: (string|null);

            /** RemoteWorkspaceView takeover */
            takeover?: (muster.v1.IDesktopTakeoverPrompt|null);

            /** RemoteWorkspaceView nativeSession */
            nativeSession?: (number|Long|null);

            /** RemoteWorkspaceView mouse */
            mouse?: (boolean|null);

            /** RemoteWorkspaceView keyboard */
            keyboard?: (boolean|null);

            /** RemoteWorkspaceView settings */
            settings?: (muster.v1.IDesktopStreamSettings|null);

            /** RemoteWorkspaceView jpeg */
            jpeg?: (Uint8Array|null);
        }

        /** Represents a RemoteWorkspaceView. */
        class RemoteWorkspaceView implements IRemoteWorkspaceView {

            /**
             * Constructs a new RemoteWorkspaceView.
             * @param [properties] Properties to set
             */
            constructor(properties?: muster.app.IRemoteWorkspaceView);

            /** RemoteWorkspaceView devices. */
            public devices: muster.app.IRemoteDevice[];

            /** RemoteWorkspaceView selectedDevice. */
            public selectedDevice: string;

            /** RemoteWorkspaceView canConnect. */
            public canConnect: boolean;

            /** RemoteWorkspaceView sessionOpen. */
            public sessionOpen: boolean;

            /** RemoteWorkspaceView status. */
            public status: string;

            /** RemoteWorkspaceView takeover. */
            public takeover?: (muster.v1.IDesktopTakeoverPrompt|null);

            /** RemoteWorkspaceView nativeSession. */
            public nativeSession: (number|Long);

            /** RemoteWorkspaceView mouse. */
            public mouse: boolean;

            /** RemoteWorkspaceView keyboard. */
            public keyboard: boolean;

            /** RemoteWorkspaceView settings. */
            public settings?: (muster.v1.IDesktopStreamSettings|null);

            /** RemoteWorkspaceView jpeg. */
            public jpeg: Uint8Array;

            /**
             * Creates a new RemoteWorkspaceView instance using the specified properties.
             * @param [properties] Properties to set
             * @returns RemoteWorkspaceView instance
             */
            public static create(properties?: muster.app.IRemoteWorkspaceView): muster.app.RemoteWorkspaceView;

            /**
             * Encodes the specified RemoteWorkspaceView message. Does not implicitly {@link muster.app.RemoteWorkspaceView.verify|verify} messages.
             * @param message RemoteWorkspaceView message or plain object to encode
             * @param [writer] Writer to encode to
             * @returns Writer
             */
            public static encode(message: muster.app.IRemoteWorkspaceView, writer?: $protobuf.Writer): $protobuf.Writer;

            /**
             * Decodes a RemoteWorkspaceView message from the specified reader or buffer.
             * @param reader Reader or buffer to decode from
             * @param [length] Message length if known beforehand
             * @returns RemoteWorkspaceView
             * @throws {Error} If the payload is not a reader or valid buffer
             * @throws {$protobuf.util.ProtocolError} If required fields are missing
             */
            public static decode(reader: ($protobuf.Reader|Uint8Array), length?: number): muster.app.RemoteWorkspaceView;

            /**
             * Gets the default type url for RemoteWorkspaceView
             * @param [typeUrlPrefix] your custom typeUrlPrefix(default "type.googleapis.com")
             * @returns The default type url
             */
            public static getTypeUrl(typeUrlPrefix?: string): string;
        }

        /** Properties of a MulticaSelect. */
        interface IMulticaSelect {

            /** MulticaSelect deviceId */
            deviceId?: (string|null);
        }

        /** Represents a MulticaSelect. */
        class MulticaSelect implements IMulticaSelect {

            /**
             * Constructs a new MulticaSelect.
             * @param [properties] Properties to set
             */
            constructor(properties?: muster.app.IMulticaSelect);

            /** MulticaSelect deviceId. */
            public deviceId: string;

            /**
             * Creates a new MulticaSelect instance using the specified properties.
             * @param [properties] Properties to set
             * @returns MulticaSelect instance
             */
            public static create(properties?: muster.app.IMulticaSelect): muster.app.MulticaSelect;

            /**
             * Encodes the specified MulticaSelect message. Does not implicitly {@link muster.app.MulticaSelect.verify|verify} messages.
             * @param message MulticaSelect message or plain object to encode
             * @param [writer] Writer to encode to
             * @returns Writer
             */
            public static encode(message: muster.app.IMulticaSelect, writer?: $protobuf.Writer): $protobuf.Writer;

            /**
             * Decodes a MulticaSelect message from the specified reader or buffer.
             * @param reader Reader or buffer to decode from
             * @param [length] Message length if known beforehand
             * @returns MulticaSelect
             * @throws {Error} If the payload is not a reader or valid buffer
             * @throws {$protobuf.util.ProtocolError} If required fields are missing
             */
            public static decode(reader: ($protobuf.Reader|Uint8Array), length?: number): muster.app.MulticaSelect;

            /**
             * Gets the default type url for MulticaSelect
             * @param [typeUrlPrefix] your custom typeUrlPrefix(default "type.googleapis.com")
             * @returns The default type url
             */
            public static getTypeUrl(typeUrlPrefix?: string): string;
        }

        /** Properties of a MulticaDevice. */
        interface IMulticaDevice {

            /** MulticaDevice deviceId */
            deviceId?: (string|null);

            /** MulticaDevice name */
            name?: (string|null);

            /** MulticaDevice connected */
            connected?: (boolean|null);

            /** MulticaDevice service */
            service?: (muster.v1.IMulticaService|null);
        }

        /** Represents a MulticaDevice. */
        class MulticaDevice implements IMulticaDevice {

            /**
             * Constructs a new MulticaDevice.
             * @param [properties] Properties to set
             */
            constructor(properties?: muster.app.IMulticaDevice);

            /** MulticaDevice deviceId. */
            public deviceId: string;

            /** MulticaDevice name. */
            public name: string;

            /** MulticaDevice connected. */
            public connected: boolean;

            /** MulticaDevice service. */
            public service?: (muster.v1.IMulticaService|null);

            /**
             * Creates a new MulticaDevice instance using the specified properties.
             * @param [properties] Properties to set
             * @returns MulticaDevice instance
             */
            public static create(properties?: muster.app.IMulticaDevice): muster.app.MulticaDevice;

            /**
             * Encodes the specified MulticaDevice message. Does not implicitly {@link muster.app.MulticaDevice.verify|verify} messages.
             * @param message MulticaDevice message or plain object to encode
             * @param [writer] Writer to encode to
             * @returns Writer
             */
            public static encode(message: muster.app.IMulticaDevice, writer?: $protobuf.Writer): $protobuf.Writer;

            /**
             * Decodes a MulticaDevice message from the specified reader or buffer.
             * @param reader Reader or buffer to decode from
             * @param [length] Message length if known beforehand
             * @returns MulticaDevice
             * @throws {Error} If the payload is not a reader or valid buffer
             * @throws {$protobuf.util.ProtocolError} If required fields are missing
             */
            public static decode(reader: ($protobuf.Reader|Uint8Array), length?: number): muster.app.MulticaDevice;

            /**
             * Gets the default type url for MulticaDevice
             * @param [typeUrlPrefix] your custom typeUrlPrefix(default "type.googleapis.com")
             * @returns The default type url
             */
            public static getTypeUrl(typeUrlPrefix?: string): string;
        }

        /** Properties of a MulticaWorkspaceView. */
        interface IMulticaWorkspaceView {

            /** MulticaWorkspaceView visible */
            visible?: (boolean|null);

            /** MulticaWorkspaceView selectedDevice */
            selectedDevice?: (string|null);

            /** MulticaWorkspaceView devices */
            devices?: (muster.app.IMulticaDevice[]|null);

            /** MulticaWorkspaceView localService */
            localService?: (muster.v1.IMulticaService|null);

            /** MulticaWorkspaceView selectedIsLocal */
            selectedIsLocal?: (boolean|null);

            /** MulticaWorkspaceView mutationBusy */
            mutationBusy?: (boolean|null);

            /** MulticaWorkspaceView mutationMessage */
            mutationMessage?: (string|null);

            /** MulticaWorkspaceView mutationResult */
            mutationResult?: (number|Long|null);

            /** MulticaWorkspaceView mutationApplied */
            mutationApplied?: (boolean|null);

            /** MulticaWorkspaceView mutationUncertain */
            mutationUncertain?: (boolean|null);
        }

        /** Represents a MulticaWorkspaceView. */
        class MulticaWorkspaceView implements IMulticaWorkspaceView {

            /**
             * Constructs a new MulticaWorkspaceView.
             * @param [properties] Properties to set
             */
            constructor(properties?: muster.app.IMulticaWorkspaceView);

            /** MulticaWorkspaceView visible. */
            public visible: boolean;

            /** MulticaWorkspaceView selectedDevice. */
            public selectedDevice: string;

            /** MulticaWorkspaceView devices. */
            public devices: muster.app.IMulticaDevice[];

            /** MulticaWorkspaceView localService. */
            public localService?: (muster.v1.IMulticaService|null);

            /** MulticaWorkspaceView selectedIsLocal. */
            public selectedIsLocal: boolean;

            /** MulticaWorkspaceView mutationBusy. */
            public mutationBusy: boolean;

            /** MulticaWorkspaceView mutationMessage. */
            public mutationMessage: string;

            /** MulticaWorkspaceView mutationResult. */
            public mutationResult: (number|Long);

            /** MulticaWorkspaceView mutationApplied. */
            public mutationApplied: boolean;

            /** MulticaWorkspaceView mutationUncertain. */
            public mutationUncertain: boolean;

            /**
             * Creates a new MulticaWorkspaceView instance using the specified properties.
             * @param [properties] Properties to set
             * @returns MulticaWorkspaceView instance
             */
            public static create(properties?: muster.app.IMulticaWorkspaceView): muster.app.MulticaWorkspaceView;

            /**
             * Encodes the specified MulticaWorkspaceView message. Does not implicitly {@link muster.app.MulticaWorkspaceView.verify|verify} messages.
             * @param message MulticaWorkspaceView message or plain object to encode
             * @param [writer] Writer to encode to
             * @returns Writer
             */
            public static encode(message: muster.app.IMulticaWorkspaceView, writer?: $protobuf.Writer): $protobuf.Writer;

            /**
             * Decodes a MulticaWorkspaceView message from the specified reader or buffer.
             * @param reader Reader or buffer to decode from
             * @param [length] Message length if known beforehand
             * @returns MulticaWorkspaceView
             * @throws {Error} If the payload is not a reader or valid buffer
             * @throws {$protobuf.util.ProtocolError} If required fields are missing
             */
            public static decode(reader: ($protobuf.Reader|Uint8Array), length?: number): muster.app.MulticaWorkspaceView;

            /**
             * Gets the default type url for MulticaWorkspaceView
             * @param [typeUrlPrefix] your custom typeUrlPrefix(default "type.googleapis.com")
             * @returns The default type url
             */
            public static getTypeUrl(typeUrlPrefix?: string): string;
        }

        /** Properties of a ViewModel. */
        interface IViewModel {

            /** ViewModel screen */
            screen?: (muster.app.Screen|null);

            /** ViewModel toasts */
            toasts?: (muster.app.IToast[]|null);

            /** ViewModel busy */
            busy?: (boolean|null);

            /** ViewModel self */
            self?: (muster.v1.IDeviceInfo|null);

            /** ViewModel network */
            network?: (muster.v1.INetworkStatus|null);

            /** ViewModel pending */
            pending?: (muster.v1.IPendingJoin[]|null);

            /** ViewModel selectedDevice */
            selectedDevice?: (string|null);

            /** ViewModel invite */
            invite?: (muster.app.IInviteView|null);

            /** ViewModel join */
            join?: (muster.app.IJoinView|null);

            /** ViewModel agents */
            agents?: (muster.app.IAgentsView|null);

            /** ViewModel chat */
            chat?: (muster.app.IChatView|null);

            /** ViewModel terminals */
            terminals?: (muster.app.ITerminalsView|null);

            /** ViewModel terminal */
            terminal?: (muster.app.ITerminalView|null);

            /** ViewModel policy */
            policy?: (muster.v1.IPolicy|null);

            /** ViewModel applicationAccess */
            applicationAccess?: (muster.app.IApplicationAccessView|null);

            /** ViewModel embedded */
            embedded?: (boolean|null);

            /** ViewModel files */
            files?: (muster.app.IFilesView|null);

            /** ViewModel file */
            file?: (muster.app.IFileView|null);

            /** ViewModel git */
            git?: (muster.app.IGitView|null);

            /** ViewModel serviceDevices */
            serviceDevices?: (muster.v1.IMemberView[]|null);

            /** ViewModel selectedDeviceHasServices */
            selectedDeviceHasServices?: (boolean|null);

            /** ViewModel localDeviceHasServices */
            localDeviceHasServices?: (boolean|null);

            /** ViewModel browser */
            browser?: (muster.app.IBrowserView|null);

            /** ViewModel canGoBack */
            canGoBack?: (boolean|null);

            /** ViewModel desktopSetup */
            desktopSetup?: (muster.app.IDesktopSetupView|null);

            /** ViewModel desktopUpdate */
            desktopUpdate?: (muster.app.IDesktopUpdateView|null);

            /** ViewModel desktopChats */
            desktopChats?: (muster.app.IDesktopChatsView|null);

            /** ViewModel workspace */
            workspace?: (muster.app.Screen|null);

            /** ViewModel canInvite */
            canInvite?: (boolean|null);

            /** ViewModel deviceAccess */
            deviceAccess?: (muster.app.IAccessView|null);

            /** ViewModel joinAccess */
            joinAccess?: (muster.app.IAccessView|null);

            /** ViewModel deviceLockedUse */
            deviceLockedUse?: (muster.app.IDeviceLockedUseView[]|null);

            /** ViewModel remoteWorkspace */
            remoteWorkspace?: (muster.app.IRemoteWorkspaceView|null);

            /** ViewModel deviceActions */
            deviceActions?: (muster.app.IDeviceActions|null);

            /** ViewModel multica */
            multica?: (muster.v1.IMulticaStatus|null);

            /** ViewModel multicaPage */
            multicaPage?: (muster.v1.IMulticaPage|null);

            /** ViewModel vision */
            vision?: (muster.v1.IVisionStatus|null);

            /** ViewModel voiceInput */
            voiceInput?: (muster.v1.IVoiceInputStatus|null);

            /** ViewModel navigationPath */
            navigationPath?: (muster.app.Screen[]|null);

            /** ViewModel multicaWorkspace */
            multicaWorkspace?: (muster.app.IMulticaWorkspaceView|null);

            /** ViewModel requireLockedUseAuth */
            requireLockedUseAuth?: (boolean|null);

            /** ViewModel deviceBlackout */
            deviceBlackout?: (muster.app.IDeviceBlackoutView[]|null);

            /** ViewModel sessionLoad */
            sessionLoad?: (muster.app.ISessionLoadMarker|null);

            /** ViewModel fileGuard */
            fileGuard?: (muster.app.IFileGuardView|null);
        }

        /** Represents a ViewModel. */
        class ViewModel implements IViewModel {

            /**
             * Constructs a new ViewModel.
             * @param [properties] Properties to set
             */
            constructor(properties?: muster.app.IViewModel);

            /** ViewModel screen. */
            public screen: muster.app.Screen;

            /** ViewModel toasts. */
            public toasts: muster.app.IToast[];

            /** ViewModel busy. */
            public busy: boolean;

            /** ViewModel self. */
            public self?: (muster.v1.IDeviceInfo|null);

            /** ViewModel network. */
            public network?: (muster.v1.INetworkStatus|null);

            /** ViewModel pending. */
            public pending: muster.v1.IPendingJoin[];

            /** ViewModel selectedDevice. */
            public selectedDevice: string;

            /** ViewModel invite. */
            public invite?: (muster.app.IInviteView|null);

            /** ViewModel join. */
            public join?: (muster.app.IJoinView|null);

            /** ViewModel agents. */
            public agents?: (muster.app.IAgentsView|null);

            /** ViewModel chat. */
            public chat?: (muster.app.IChatView|null);

            /** ViewModel terminals. */
            public terminals?: (muster.app.ITerminalsView|null);

            /** ViewModel terminal. */
            public terminal?: (muster.app.ITerminalView|null);

            /** ViewModel policy. */
            public policy?: (muster.v1.IPolicy|null);

            /** ViewModel applicationAccess. */
            public applicationAccess?: (muster.app.IApplicationAccessView|null);

            /** ViewModel embedded. */
            public embedded: boolean;

            /** ViewModel files. */
            public files?: (muster.app.IFilesView|null);

            /** ViewModel file. */
            public file?: (muster.app.IFileView|null);

            /** ViewModel git. */
            public git?: (muster.app.IGitView|null);

            /** ViewModel serviceDevices. */
            public serviceDevices: muster.v1.IMemberView[];

            /** ViewModel selectedDeviceHasServices. */
            public selectedDeviceHasServices: boolean;

            /** ViewModel localDeviceHasServices. */
            public localDeviceHasServices: boolean;

            /** ViewModel browser. */
            public browser?: (muster.app.IBrowserView|null);

            /** ViewModel canGoBack. */
            public canGoBack: boolean;

            /** ViewModel desktopSetup. */
            public desktopSetup?: (muster.app.IDesktopSetupView|null);

            /** ViewModel desktopUpdate. */
            public desktopUpdate?: (muster.app.IDesktopUpdateView|null);

            /** ViewModel desktopChats. */
            public desktopChats?: (muster.app.IDesktopChatsView|null);

            /** ViewModel workspace. */
            public workspace: muster.app.Screen;

            /** ViewModel canInvite. */
            public canInvite: boolean;

            /** ViewModel deviceAccess. */
            public deviceAccess?: (muster.app.IAccessView|null);

            /** ViewModel joinAccess. */
            public joinAccess?: (muster.app.IAccessView|null);

            /** ViewModel deviceLockedUse. */
            public deviceLockedUse: muster.app.IDeviceLockedUseView[];

            /** ViewModel remoteWorkspace. */
            public remoteWorkspace?: (muster.app.IRemoteWorkspaceView|null);

            /** ViewModel deviceActions. */
            public deviceActions?: (muster.app.IDeviceActions|null);

            /** ViewModel multica. */
            public multica?: (muster.v1.IMulticaStatus|null);

            /** ViewModel multicaPage. */
            public multicaPage?: (muster.v1.IMulticaPage|null);

            /** ViewModel vision. */
            public vision?: (muster.v1.IVisionStatus|null);

            /** ViewModel voiceInput. */
            public voiceInput?: (muster.v1.IVoiceInputStatus|null);

            /** ViewModel navigationPath. */
            public navigationPath: muster.app.Screen[];

            /** ViewModel multicaWorkspace. */
            public multicaWorkspace?: (muster.app.IMulticaWorkspaceView|null);

            /** ViewModel requireLockedUseAuth. */
            public requireLockedUseAuth: boolean;

            /** ViewModel deviceBlackout. */
            public deviceBlackout: muster.app.IDeviceBlackoutView[];

            /** ViewModel sessionLoad. */
            public sessionLoad?: (muster.app.ISessionLoadMarker|null);

            /** ViewModel fileGuard. */
            public fileGuard?: (muster.app.IFileGuardView|null);

            /**
             * Creates a new ViewModel instance using the specified properties.
             * @param [properties] Properties to set
             * @returns ViewModel instance
             */
            public static create(properties?: muster.app.IViewModel): muster.app.ViewModel;

            /**
             * Encodes the specified ViewModel message. Does not implicitly {@link muster.app.ViewModel.verify|verify} messages.
             * @param message ViewModel message or plain object to encode
             * @param [writer] Writer to encode to
             * @returns Writer
             */
            public static encode(message: muster.app.IViewModel, writer?: $protobuf.Writer): $protobuf.Writer;

            /**
             * Decodes a ViewModel message from the specified reader or buffer.
             * @param reader Reader or buffer to decode from
             * @param [length] Message length if known beforehand
             * @returns ViewModel
             * @throws {Error} If the payload is not a reader or valid buffer
             * @throws {$protobuf.util.ProtocolError} If required fields are missing
             */
            public static decode(reader: ($protobuf.Reader|Uint8Array), length?: number): muster.app.ViewModel;

            /**
             * Gets the default type url for ViewModel
             * @param [typeUrlPrefix] your custom typeUrlPrefix(default "type.googleapis.com")
             * @returns The default type url
             */
            public static getTypeUrl(typeUrlPrefix?: string): string;
        }

        /** Properties of a DeviceActions. */
        interface IDeviceActions {

            /** DeviceActions canCover */
            canCover?: (boolean|null);

            /** DeviceActions canSsh */
            canSsh?: (boolean|null);

            /** DeviceActions showAccess */
            showAccess?: (boolean|null);

            /** DeviceActions canEditAccess */
            canEditAccess?: (boolean|null);

            /** DeviceActions presenceEnrolled */
            presenceEnrolled?: (boolean|null);

            /** DeviceActions canRemove */
            canRemove?: (boolean|null);

            /** DeviceActions canRename */
            canRename?: (boolean|null);

            /** DeviceActions canShareDesktop */
            canShareDesktop?: (boolean|null);

            /** DeviceActions canViewDesktop */
            canViewDesktop?: (boolean|null);

            /** DeviceActions desktopSessionOpen */
            desktopSessionOpen?: (boolean|null);

            /** DeviceActions desktopSessionText */
            desktopSessionText?: (string|null);

            /** DeviceActions desktopTakeover */
            desktopTakeover?: (muster.v1.IDesktopTakeoverPrompt|null);

            /** DeviceActions blackout */
            blackout?: (muster.v1.IDisplayBlackout|null);
        }

        /** Represents a DeviceActions. */
        class DeviceActions implements IDeviceActions {

            /**
             * Constructs a new DeviceActions.
             * @param [properties] Properties to set
             */
            constructor(properties?: muster.app.IDeviceActions);

            /** DeviceActions canCover. */
            public canCover: boolean;

            /** DeviceActions canSsh. */
            public canSsh: boolean;

            /** DeviceActions showAccess. */
            public showAccess: boolean;

            /** DeviceActions canEditAccess. */
            public canEditAccess: boolean;

            /** DeviceActions presenceEnrolled. */
            public presenceEnrolled?: (boolean|null);

            /** DeviceActions canRemove. */
            public canRemove: boolean;

            /** DeviceActions canRename. */
            public canRename: boolean;

            /** DeviceActions canShareDesktop. */
            public canShareDesktop: boolean;

            /** DeviceActions canViewDesktop. */
            public canViewDesktop: boolean;

            /** DeviceActions desktopSessionOpen. */
            public desktopSessionOpen: boolean;

            /** DeviceActions desktopSessionText. */
            public desktopSessionText: string;

            /** DeviceActions desktopTakeover. */
            public desktopTakeover?: (muster.v1.IDesktopTakeoverPrompt|null);

            /** DeviceActions blackout. */
            public blackout?: (muster.v1.IDisplayBlackout|null);

            /**
             * Creates a new DeviceActions instance using the specified properties.
             * @param [properties] Properties to set
             * @returns DeviceActions instance
             */
            public static create(properties?: muster.app.IDeviceActions): muster.app.DeviceActions;

            /**
             * Encodes the specified DeviceActions message. Does not implicitly {@link muster.app.DeviceActions.verify|verify} messages.
             * @param message DeviceActions message or plain object to encode
             * @param [writer] Writer to encode to
             * @returns Writer
             */
            public static encode(message: muster.app.IDeviceActions, writer?: $protobuf.Writer): $protobuf.Writer;

            /**
             * Decodes a DeviceActions message from the specified reader or buffer.
             * @param reader Reader or buffer to decode from
             * @param [length] Message length if known beforehand
             * @returns DeviceActions
             * @throws {Error} If the payload is not a reader or valid buffer
             * @throws {$protobuf.util.ProtocolError} If required fields are missing
             */
            public static decode(reader: ($protobuf.Reader|Uint8Array), length?: number): muster.app.DeviceActions;

            /**
             * Gets the default type url for DeviceActions
             * @param [typeUrlPrefix] your custom typeUrlPrefix(default "type.googleapis.com")
             * @returns The default type url
             */
            public static getTypeUrl(typeUrlPrefix?: string): string;
        }

        /** Properties of a DesktopChatsView. */
        interface IDesktopChatsView {

            /** DesktopChatsView deviceId */
            deviceId?: (string|null);

            /** DesktopChatsView deviceName */
            deviceName?: (string|null);

            /** DesktopChatsView provider */
            provider?: (string|null);

            /** DesktopChatsView catalog */
            catalog?: (muster.v1.IAgentChatCatalog|null);

            /** DesktopChatsView loading */
            loading?: (boolean|null);

            /** DesktopChatsView error */
            error?: (string|null);

            /** DesktopChatsView opening */
            opening?: (string|null);

            /** DesktopChatsView choices */
            choices?: (muster.app.IChatProvider[]|null);
        }

        /** Represents a DesktopChatsView. */
        class DesktopChatsView implements IDesktopChatsView {

            /**
             * Constructs a new DesktopChatsView.
             * @param [properties] Properties to set
             */
            constructor(properties?: muster.app.IDesktopChatsView);

            /** DesktopChatsView deviceId. */
            public deviceId: string;

            /** DesktopChatsView deviceName. */
            public deviceName: string;

            /** DesktopChatsView provider. */
            public provider: string;

            /** DesktopChatsView catalog. */
            public catalog?: (muster.v1.IAgentChatCatalog|null);

            /** DesktopChatsView loading. */
            public loading: boolean;

            /** DesktopChatsView error. */
            public error: string;

            /** DesktopChatsView opening. */
            public opening: string;

            /** DesktopChatsView choices. */
            public choices: muster.app.IChatProvider[];

            /**
             * Creates a new DesktopChatsView instance using the specified properties.
             * @param [properties] Properties to set
             * @returns DesktopChatsView instance
             */
            public static create(properties?: muster.app.IDesktopChatsView): muster.app.DesktopChatsView;

            /**
             * Encodes the specified DesktopChatsView message. Does not implicitly {@link muster.app.DesktopChatsView.verify|verify} messages.
             * @param message DesktopChatsView message or plain object to encode
             * @param [writer] Writer to encode to
             * @returns Writer
             */
            public static encode(message: muster.app.IDesktopChatsView, writer?: $protobuf.Writer): $protobuf.Writer;

            /**
             * Decodes a DesktopChatsView message from the specified reader or buffer.
             * @param reader Reader or buffer to decode from
             * @param [length] Message length if known beforehand
             * @returns DesktopChatsView
             * @throws {Error} If the payload is not a reader or valid buffer
             * @throws {$protobuf.util.ProtocolError} If required fields are missing
             */
            public static decode(reader: ($protobuf.Reader|Uint8Array), length?: number): muster.app.DesktopChatsView;

            /**
             * Gets the default type url for DesktopChatsView
             * @param [typeUrlPrefix] your custom typeUrlPrefix(default "type.googleapis.com")
             * @returns The default type url
             */
            public static getTypeUrl(typeUrlPrefix?: string): string;
        }

        /** Properties of a ChatProvider. */
        interface IChatProvider {

            /** ChatProvider id */
            id?: (string|null);

            /** ChatProvider label */
            label?: (string|null);
        }

        /** Represents a ChatProvider. */
        class ChatProvider implements IChatProvider {

            /**
             * Constructs a new ChatProvider.
             * @param [properties] Properties to set
             */
            constructor(properties?: muster.app.IChatProvider);

            /** ChatProvider id. */
            public id: string;

            /** ChatProvider label. */
            public label: string;

            /**
             * Creates a new ChatProvider instance using the specified properties.
             * @param [properties] Properties to set
             * @returns ChatProvider instance
             */
            public static create(properties?: muster.app.IChatProvider): muster.app.ChatProvider;

            /**
             * Encodes the specified ChatProvider message. Does not implicitly {@link muster.app.ChatProvider.verify|verify} messages.
             * @param message ChatProvider message or plain object to encode
             * @param [writer] Writer to encode to
             * @returns Writer
             */
            public static encode(message: muster.app.IChatProvider, writer?: $protobuf.Writer): $protobuf.Writer;

            /**
             * Decodes a ChatProvider message from the specified reader or buffer.
             * @param reader Reader or buffer to decode from
             * @param [length] Message length if known beforehand
             * @returns ChatProvider
             * @throws {Error} If the payload is not a reader or valid buffer
             * @throws {$protobuf.util.ProtocolError} If required fields are missing
             */
            public static decode(reader: ($protobuf.Reader|Uint8Array), length?: number): muster.app.ChatProvider;

            /**
             * Gets the default type url for ChatProvider
             * @param [typeUrlPrefix] your custom typeUrlPrefix(default "type.googleapis.com")
             * @returns The default type url
             */
            public static getTypeUrl(typeUrlPrefix?: string): string;
        }

        /** Properties of an AccessView. */
        interface IAccessView {

            /** AccessView sections */
            sections?: (muster.app.IAccessSection[]|null);

            /** AccessView networkAdvanced */
            networkAdvanced?: (boolean|null);

            /** AccessView hasSavedPortRules */
            hasSavedPortRules?: (boolean|null);
        }

        /** Represents an AccessView. */
        class AccessView implements IAccessView {

            /**
             * Constructs a new AccessView.
             * @param [properties] Properties to set
             */
            constructor(properties?: muster.app.IAccessView);

            /** AccessView sections. */
            public sections: muster.app.IAccessSection[];

            /** AccessView networkAdvanced. */
            public networkAdvanced: boolean;

            /** AccessView hasSavedPortRules. */
            public hasSavedPortRules: boolean;

            /**
             * Creates a new AccessView instance using the specified properties.
             * @param [properties] Properties to set
             * @returns AccessView instance
             */
            public static create(properties?: muster.app.IAccessView): muster.app.AccessView;

            /**
             * Encodes the specified AccessView message. Does not implicitly {@link muster.app.AccessView.verify|verify} messages.
             * @param message AccessView message or plain object to encode
             * @param [writer] Writer to encode to
             * @returns Writer
             */
            public static encode(message: muster.app.IAccessView, writer?: $protobuf.Writer): $protobuf.Writer;

            /**
             * Decodes an AccessView message from the specified reader or buffer.
             * @param reader Reader or buffer to decode from
             * @param [length] Message length if known beforehand
             * @returns AccessView
             * @throws {Error} If the payload is not a reader or valid buffer
             * @throws {$protobuf.util.ProtocolError} If required fields are missing
             */
            public static decode(reader: ($protobuf.Reader|Uint8Array), length?: number): muster.app.AccessView;

            /**
             * Gets the default type url for AccessView
             * @param [typeUrlPrefix] your custom typeUrlPrefix(default "type.googleapis.com")
             * @returns The default type url
             */
            public static getTypeUrl(typeUrlPrefix?: string): string;
        }

        /** Properties of an AccessSection. */
        interface IAccessSection {

            /** AccessSection id */
            id?: (string|null);

            /** AccessSection title */
            title?: (string|null);

            /** AccessSection footer */
            footer?: (string|null);

            /** AccessSection summary */
            summary?: (string|null);

            /** AccessSection toggle */
            toggle?: (muster.app.IAccessItem|null);

            /** AccessSection items */
            items?: (muster.app.IAccessItem[]|null);
        }

        /** Represents an AccessSection. */
        class AccessSection implements IAccessSection {

            /**
             * Constructs a new AccessSection.
             * @param [properties] Properties to set
             */
            constructor(properties?: muster.app.IAccessSection);

            /** AccessSection id. */
            public id: string;

            /** AccessSection title. */
            public title: string;

            /** AccessSection footer. */
            public footer: string;

            /** AccessSection summary. */
            public summary: string;

            /** AccessSection toggle. */
            public toggle?: (muster.app.IAccessItem|null);

            /** AccessSection items. */
            public items: muster.app.IAccessItem[];

            /**
             * Creates a new AccessSection instance using the specified properties.
             * @param [properties] Properties to set
             * @returns AccessSection instance
             */
            public static create(properties?: muster.app.IAccessSection): muster.app.AccessSection;

            /**
             * Encodes the specified AccessSection message. Does not implicitly {@link muster.app.AccessSection.verify|verify} messages.
             * @param message AccessSection message or plain object to encode
             * @param [writer] Writer to encode to
             * @returns Writer
             */
            public static encode(message: muster.app.IAccessSection, writer?: $protobuf.Writer): $protobuf.Writer;

            /**
             * Decodes an AccessSection message from the specified reader or buffer.
             * @param reader Reader or buffer to decode from
             * @param [length] Message length if known beforehand
             * @returns AccessSection
             * @throws {Error} If the payload is not a reader or valid buffer
             * @throws {$protobuf.util.ProtocolError} If required fields are missing
             */
            public static decode(reader: ($protobuf.Reader|Uint8Array), length?: number): muster.app.AccessSection;

            /**
             * Gets the default type url for AccessSection
             * @param [typeUrlPrefix] your custom typeUrlPrefix(default "type.googleapis.com")
             * @returns The default type url
             */
            public static getTypeUrl(typeUrlPrefix?: string): string;
        }

        /** Properties of an AccessItem. */
        interface IAccessItem {

            /** AccessItem scope */
            scope?: (string|null);

            /** AccessItem label */
            label?: (string|null);

            /** AccessItem granted */
            granted?: (boolean|null);

            /** AccessItem requiresToggle */
            requiresToggle?: (boolean|null);
        }

        /** Represents an AccessItem. */
        class AccessItem implements IAccessItem {

            /**
             * Constructs a new AccessItem.
             * @param [properties] Properties to set
             */
            constructor(properties?: muster.app.IAccessItem);

            /** AccessItem scope. */
            public scope: string;

            /** AccessItem label. */
            public label: string;

            /** AccessItem granted. */
            public granted: boolean;

            /** AccessItem requiresToggle. */
            public requiresToggle: boolean;

            /**
             * Creates a new AccessItem instance using the specified properties.
             * @param [properties] Properties to set
             * @returns AccessItem instance
             */
            public static create(properties?: muster.app.IAccessItem): muster.app.AccessItem;

            /**
             * Encodes the specified AccessItem message. Does not implicitly {@link muster.app.AccessItem.verify|verify} messages.
             * @param message AccessItem message or plain object to encode
             * @param [writer] Writer to encode to
             * @returns Writer
             */
            public static encode(message: muster.app.IAccessItem, writer?: $protobuf.Writer): $protobuf.Writer;

            /**
             * Decodes an AccessItem message from the specified reader or buffer.
             * @param reader Reader or buffer to decode from
             * @param [length] Message length if known beforehand
             * @returns AccessItem
             * @throws {Error} If the payload is not a reader or valid buffer
             * @throws {$protobuf.util.ProtocolError} If required fields are missing
             */
            public static decode(reader: ($protobuf.Reader|Uint8Array), length?: number): muster.app.AccessItem;

            /**
             * Gets the default type url for AccessItem
             * @param [typeUrlPrefix] your custom typeUrlPrefix(default "type.googleapis.com")
             * @returns The default type url
             */
            public static getTypeUrl(typeUrlPrefix?: string): string;
        }

        /** Properties of a DesktopSetupView. */
        interface IDesktopSetupView {

            /** DesktopSetupView visible */
            visible?: (boolean|null);

            /** DesktopSetupView accessibilityReady */
            accessibilityReady?: (boolean|null);

            /** DesktopSetupView pluginReady */
            pluginReady?: (boolean|null);

            /** DesktopSetupView checking */
            checking?: (boolean|null);

            /** DesktopSetupView canInstall */
            canInstall?: (boolean|null);

            /** DesktopSetupView pluginMessage */
            pluginMessage?: (string|null);

            /** DesktopSetupView error */
            error?: (string|null);

            /** DesktopSetupView restartRequired */
            restartRequired?: (boolean|null);

            /** DesktopSetupView canRestart */
            canRestart?: (boolean|null);

            /** DesktopSetupView ready */
            ready?: (boolean|null);

            /** DesktopSetupView screenRecordingReady */
            screenRecordingReady?: (boolean|null);

            /** DesktopSetupView screenRecordingMessage */
            screenRecordingMessage?: (string|null);
        }

        /** Represents a DesktopSetupView. */
        class DesktopSetupView implements IDesktopSetupView {

            /**
             * Constructs a new DesktopSetupView.
             * @param [properties] Properties to set
             */
            constructor(properties?: muster.app.IDesktopSetupView);

            /** DesktopSetupView visible. */
            public visible: boolean;

            /** DesktopSetupView accessibilityReady. */
            public accessibilityReady: boolean;

            /** DesktopSetupView pluginReady. */
            public pluginReady: boolean;

            /** DesktopSetupView checking. */
            public checking: boolean;

            /** DesktopSetupView canInstall. */
            public canInstall: boolean;

            /** DesktopSetupView pluginMessage. */
            public pluginMessage: string;

            /** DesktopSetupView error. */
            public error: string;

            /** DesktopSetupView restartRequired. */
            public restartRequired: boolean;

            /** DesktopSetupView canRestart. */
            public canRestart: boolean;

            /** DesktopSetupView ready. */
            public ready: boolean;

            /** DesktopSetupView screenRecordingReady. */
            public screenRecordingReady: boolean;

            /** DesktopSetupView screenRecordingMessage. */
            public screenRecordingMessage: string;

            /**
             * Creates a new DesktopSetupView instance using the specified properties.
             * @param [properties] Properties to set
             * @returns DesktopSetupView instance
             */
            public static create(properties?: muster.app.IDesktopSetupView): muster.app.DesktopSetupView;

            /**
             * Encodes the specified DesktopSetupView message. Does not implicitly {@link muster.app.DesktopSetupView.verify|verify} messages.
             * @param message DesktopSetupView message or plain object to encode
             * @param [writer] Writer to encode to
             * @returns Writer
             */
            public static encode(message: muster.app.IDesktopSetupView, writer?: $protobuf.Writer): $protobuf.Writer;

            /**
             * Decodes a DesktopSetupView message from the specified reader or buffer.
             * @param reader Reader or buffer to decode from
             * @param [length] Message length if known beforehand
             * @returns DesktopSetupView
             * @throws {Error} If the payload is not a reader or valid buffer
             * @throws {$protobuf.util.ProtocolError} If required fields are missing
             */
            public static decode(reader: ($protobuf.Reader|Uint8Array), length?: number): muster.app.DesktopSetupView;

            /**
             * Gets the default type url for DesktopSetupView
             * @param [typeUrlPrefix] your custom typeUrlPrefix(default "type.googleapis.com")
             * @returns The default type url
             */
            public static getTypeUrl(typeUrlPrefix?: string): string;
        }

        /** Properties of a Toast. */
        interface IToast {

            /** Toast id */
            id?: (string|null);

            /** Toast text */
            text?: (string|null);

            /** Toast error */
            error?: (boolean|null);
        }

        /** Represents a Toast. */
        class Toast implements IToast {

            /**
             * Constructs a new Toast.
             * @param [properties] Properties to set
             */
            constructor(properties?: muster.app.IToast);

            /** Toast id. */
            public id: string;

            /** Toast text. */
            public text: string;

            /** Toast error. */
            public error: boolean;

            /**
             * Creates a new Toast instance using the specified properties.
             * @param [properties] Properties to set
             * @returns Toast instance
             */
            public static create(properties?: muster.app.IToast): muster.app.Toast;

            /**
             * Encodes the specified Toast message. Does not implicitly {@link muster.app.Toast.verify|verify} messages.
             * @param message Toast message or plain object to encode
             * @param [writer] Writer to encode to
             * @returns Writer
             */
            public static encode(message: muster.app.IToast, writer?: $protobuf.Writer): $protobuf.Writer;

            /**
             * Decodes a Toast message from the specified reader or buffer.
             * @param reader Reader or buffer to decode from
             * @param [length] Message length if known beforehand
             * @returns Toast
             * @throws {Error} If the payload is not a reader or valid buffer
             * @throws {$protobuf.util.ProtocolError} If required fields are missing
             */
            public static decode(reader: ($protobuf.Reader|Uint8Array), length?: number): muster.app.Toast;

            /**
             * Gets the default type url for Toast
             * @param [typeUrlPrefix] your custom typeUrlPrefix(default "type.googleapis.com")
             * @returns The default type url
             */
            public static getTypeUrl(typeUrlPrefix?: string): string;
        }

        /** Properties of an InviteView. */
        interface IInviteView {

            /** InviteView text */
            text?: (string|null);

            /** InviteView expiresUnix */
            expiresUnix?: (number|Long|null);
        }

        /** Represents an InviteView. */
        class InviteView implements IInviteView {

            /**
             * Constructs a new InviteView.
             * @param [properties] Properties to set
             */
            constructor(properties?: muster.app.IInviteView);

            /** InviteView text. */
            public text: string;

            /** InviteView expiresUnix. */
            public expiresUnix: (number|Long);

            /**
             * Creates a new InviteView instance using the specified properties.
             * @param [properties] Properties to set
             * @returns InviteView instance
             */
            public static create(properties?: muster.app.IInviteView): muster.app.InviteView;

            /**
             * Encodes the specified InviteView message. Does not implicitly {@link muster.app.InviteView.verify|verify} messages.
             * @param message InviteView message or plain object to encode
             * @param [writer] Writer to encode to
             * @returns Writer
             */
            public static encode(message: muster.app.IInviteView, writer?: $protobuf.Writer): $protobuf.Writer;

            /**
             * Decodes an InviteView message from the specified reader or buffer.
             * @param reader Reader or buffer to decode from
             * @param [length] Message length if known beforehand
             * @returns InviteView
             * @throws {Error} If the payload is not a reader or valid buffer
             * @throws {$protobuf.util.ProtocolError} If required fields are missing
             */
            public static decode(reader: ($protobuf.Reader|Uint8Array), length?: number): muster.app.InviteView;

            /**
             * Gets the default type url for InviteView
             * @param [typeUrlPrefix] your custom typeUrlPrefix(default "type.googleapis.com")
             * @returns The default type url
             */
            public static getTypeUrl(typeUrlPrefix?: string): string;
        }

        /** Properties of a JoinView. */
        interface IJoinView {

            /** JoinView phase */
            phase?: (string|null);

            /** JoinView message */
            message?: (string|null);
        }

        /** Represents a JoinView. */
        class JoinView implements IJoinView {

            /**
             * Constructs a new JoinView.
             * @param [properties] Properties to set
             */
            constructor(properties?: muster.app.IJoinView);

            /** JoinView phase. */
            public phase: string;

            /** JoinView message. */
            public message: string;

            /**
             * Creates a new JoinView instance using the specified properties.
             * @param [properties] Properties to set
             * @returns JoinView instance
             */
            public static create(properties?: muster.app.IJoinView): muster.app.JoinView;

            /**
             * Encodes the specified JoinView message. Does not implicitly {@link muster.app.JoinView.verify|verify} messages.
             * @param message JoinView message or plain object to encode
             * @param [writer] Writer to encode to
             * @returns Writer
             */
            public static encode(message: muster.app.IJoinView, writer?: $protobuf.Writer): $protobuf.Writer;

            /**
             * Decodes a JoinView message from the specified reader or buffer.
             * @param reader Reader or buffer to decode from
             * @param [length] Message length if known beforehand
             * @returns JoinView
             * @throws {Error} If the payload is not a reader or valid buffer
             * @throws {$protobuf.util.ProtocolError} If required fields are missing
             */
            public static decode(reader: ($protobuf.Reader|Uint8Array), length?: number): muster.app.JoinView;

            /**
             * Gets the default type url for JoinView
             * @param [typeUrlPrefix] your custom typeUrlPrefix(default "type.googleapis.com")
             * @returns The default type url
             */
            public static getTypeUrl(typeUrlPrefix?: string): string;
        }

        /** Properties of an AgentsView. */
        interface IAgentsView {

            /** AgentsView nativeSections */
            nativeSections?: (muster.v1.IAgentSection[]|null);

            /** AgentsView sections */
            sections?: (muster.app.IAgentCatalogSection[]|null);

            /** AgentsView query */
            query?: (string|null);

            /** AgentsView searching */
            searching?: (boolean|null);

            /** AgentsView searchHasMore */
            searchHasMore?: (boolean|null);

            /** AgentsView searchNotices */
            searchNotices?: (string[]|null);

            /** AgentsView createHosts */
            createHosts?: (muster.v1.IMemberView[]|null);

            /** AgentsView createAgents */
            createAgents?: (string[]|null);

            /** AgentsView createAgentLabels */
            createAgentLabels?: ({ [k: string]: string }|null);

            /** AgentsView creating */
            creating?: (boolean|null);

            /** AgentsView nativeCreateHosts */
            nativeCreateHosts?: (muster.v1.IMemberView[]|null);

            /** AgentsView nativeCreateApps */
            nativeCreateApps?: (string[]|null);

            /** AgentsView nativeCreating */
            nativeCreating?: (boolean|null);

            /** AgentsView nativeCreateDraft */
            nativeCreateDraft?: (muster.app.INativeCreate|null);

            /** AgentsView errors */
            errors?: (string[]|null);

            /** AgentsView deviceId */
            deviceId?: (string|null);

            /** AgentsView sessions */
            sessions?: (muster.v1.IAgentSession[]|null);

            /** AgentsView launchLabels */
            launchLabels?: (string[]|null);

            /** AgentsView loading */
            loading?: (boolean|null);
        }

        /** Represents an AgentsView. */
        class AgentsView implements IAgentsView {

            /**
             * Constructs a new AgentsView.
             * @param [properties] Properties to set
             */
            constructor(properties?: muster.app.IAgentsView);

            /** AgentsView nativeSections. */
            public nativeSections: muster.v1.IAgentSection[];

            /** AgentsView sections. */
            public sections: muster.app.IAgentCatalogSection[];

            /** AgentsView query. */
            public query: string;

            /** AgentsView searching. */
            public searching: boolean;

            /** AgentsView searchHasMore. */
            public searchHasMore: boolean;

            /** AgentsView searchNotices. */
            public searchNotices: string[];

            /** AgentsView createHosts. */
            public createHosts: muster.v1.IMemberView[];

            /** AgentsView createAgents. */
            public createAgents: string[];

            /** AgentsView createAgentLabels. */
            public createAgentLabels: { [k: string]: string };

            /** AgentsView creating. */
            public creating: boolean;

            /** AgentsView nativeCreateHosts. */
            public nativeCreateHosts: muster.v1.IMemberView[];

            /** AgentsView nativeCreateApps. */
            public nativeCreateApps: string[];

            /** AgentsView nativeCreating. */
            public nativeCreating: boolean;

            /** AgentsView nativeCreateDraft. */
            public nativeCreateDraft?: (muster.app.INativeCreate|null);

            /** AgentsView errors. */
            public errors: string[];

            /** AgentsView deviceId. */
            public deviceId: string;

            /** AgentsView sessions. */
            public sessions: muster.v1.IAgentSession[];

            /** AgentsView launchLabels. */
            public launchLabels: string[];

            /** AgentsView loading. */
            public loading: boolean;

            /**
             * Creates a new AgentsView instance using the specified properties.
             * @param [properties] Properties to set
             * @returns AgentsView instance
             */
            public static create(properties?: muster.app.IAgentsView): muster.app.AgentsView;

            /**
             * Encodes the specified AgentsView message. Does not implicitly {@link muster.app.AgentsView.verify|verify} messages.
             * @param message AgentsView message or plain object to encode
             * @param [writer] Writer to encode to
             * @returns Writer
             */
            public static encode(message: muster.app.IAgentsView, writer?: $protobuf.Writer): $protobuf.Writer;

            /**
             * Decodes an AgentsView message from the specified reader or buffer.
             * @param reader Reader or buffer to decode from
             * @param [length] Message length if known beforehand
             * @returns AgentsView
             * @throws {Error} If the payload is not a reader or valid buffer
             * @throws {$protobuf.util.ProtocolError} If required fields are missing
             */
            public static decode(reader: ($protobuf.Reader|Uint8Array), length?: number): muster.app.AgentsView;

            /**
             * Gets the default type url for AgentsView
             * @param [typeUrlPrefix] your custom typeUrlPrefix(default "type.googleapis.com")
             * @returns The default type url
             */
            public static getTypeUrl(typeUrlPrefix?: string): string;
        }

        /** Properties of a ChatView. */
        interface IChatView {

            /** ChatView deviceId */
            deviceId?: (string|null);

            /** ChatView session */
            session?: (muster.v1.IAgentSession|null);

            /** ChatView interactions */
            interactions?: (muster.v1.IPendingInteraction[]|null);

            /** ChatView hasEarlier */
            hasEarlier?: (boolean|null);

            /** ChatView sending */
            sending?: (boolean|null);

            /** ChatView lockedUseStatus */
            lockedUseStatus?: (string|null);

            /** ChatView canCancelLockedUse */
            canCancelLockedUse?: (boolean|null);

            /** ChatView timeline */
            timeline?: (muster.app.IChatBlock[]|null);

            /** ChatView sentDraftId */
            sentDraftId?: (string|null);

            /** ChatView attachmentBytesLimit */
            attachmentBytesLimit?: (number|Long|null);

            /** ChatView attachmentCountLimit */
            attachmentCountLimit?: (number|null);

            /** ChatView loading */
            loading?: (boolean|null);

            /** ChatView loadError */
            loadError?: (string|null);

            /** ChatView respondingInteraction */
            respondingInteraction?: (string|null);

            /** ChatView responseError */
            responseError?: (string|null);

            /** ChatView responseUnknown */
            responseUnknown?: (boolean|null);

            /** ChatView chatOptions */
            chatOptions?: (muster.v1.IAgentChatOptions|null);

            /** ChatView chatOptionsBusy */
            chatOptionsBusy?: (boolean|null);

            /** ChatView chatOptionsError */
            chatOptionsError?: (string|null);

            /** ChatView draft */
            draft?: (muster.app.IChatDraft|null);

            /** ChatView queue */
            queue?: (muster.app.IQueuedMessagesView|null);

            /** ChatView canInterrupt */
            canInterrupt?: (boolean|null);

            /** ChatView canChooseModel */
            canChooseModel?: (boolean|null);

            /** ChatView canBrowseFiles */
            canBrowseFiles?: (boolean|null);

            /** ChatView providerLabel */
            providerLabel?: (string|null);

            /** ChatView messageCount */
            messageCount?: (number|null);

            /** ChatView unconfirmed */
            unconfirmed?: (muster.app.IUnconfirmedSend|null);

            /** ChatView contentRevision */
            contentRevision?: (number|Long|null);

            /** ChatView composerPlaceholder */
            composerPlaceholder?: (string|null);

            /** ChatView composerSuggestion */
            composerSuggestion?: (string|null);

            /** ChatView canCreateSideChat */
            canCreateSideChat?: (boolean|null);

            /** ChatView canEndSideChat */
            canEndSideChat?: (boolean|null);

            /** ChatView composerDisabledReason */
            composerDisabledReason?: (string|null);

            /** ChatView canComplete */
            canComplete?: (boolean|null);

            /** ChatView completing */
            completing?: (boolean|null);

            /** ChatView completionError */
            completionError?: (string|null);

            /** ChatView trace */
            trace?: (muster.app.ITraceSpan[]|null);

            /** ChatView terminal */
            terminal?: (muster.app.ISessionTerminalView|null);

            /** ChatView codePreview */
            codePreview?: (muster.app.ICodePreview|null);

            /** ChatView codeRuns */
            codeRuns?: (muster.app.ICodeRunView[]|null);

            /** ChatView codeError */
            codeError?: (string|null);

            /** ChatView hasNewer */
            hasNewer?: (boolean|null);

            /** ChatView compactWrapUpIds */
            compactWrapUpIds?: (string[]|null);

            /** ChatView currentModel */
            currentModel?: (string|null);

            /** ChatView currentEffort */
            currentEffort?: (string|null);

            /** ChatView modelEditable */
            modelEditable?: (boolean|null);

            /** ChatView voice */
            voice?: (muster.app.IComposerVoiceView|null);
        }

        /** Represents a ChatView. */
        class ChatView implements IChatView {

            /**
             * Constructs a new ChatView.
             * @param [properties] Properties to set
             */
            constructor(properties?: muster.app.IChatView);

            /** ChatView deviceId. */
            public deviceId: string;

            /** ChatView session. */
            public session?: (muster.v1.IAgentSession|null);

            /** ChatView interactions. */
            public interactions: muster.v1.IPendingInteraction[];

            /** ChatView hasEarlier. */
            public hasEarlier: boolean;

            /** ChatView sending. */
            public sending: boolean;

            /** ChatView lockedUseStatus. */
            public lockedUseStatus: string;

            /** ChatView canCancelLockedUse. */
            public canCancelLockedUse: boolean;

            /** ChatView timeline. */
            public timeline: muster.app.IChatBlock[];

            /** ChatView sentDraftId. */
            public sentDraftId: string;

            /** ChatView attachmentBytesLimit. */
            public attachmentBytesLimit: (number|Long);

            /** ChatView attachmentCountLimit. */
            public attachmentCountLimit: number;

            /** ChatView loading. */
            public loading: boolean;

            /** ChatView loadError. */
            public loadError: string;

            /** ChatView respondingInteraction. */
            public respondingInteraction: string;

            /** ChatView responseError. */
            public responseError: string;

            /** ChatView responseUnknown. */
            public responseUnknown: boolean;

            /** ChatView chatOptions. */
            public chatOptions?: (muster.v1.IAgentChatOptions|null);

            /** ChatView chatOptionsBusy. */
            public chatOptionsBusy: boolean;

            /** ChatView chatOptionsError. */
            public chatOptionsError: string;

            /** ChatView draft. */
            public draft?: (muster.app.IChatDraft|null);

            /** ChatView queue. */
            public queue?: (muster.app.IQueuedMessagesView|null);

            /** ChatView canInterrupt. */
            public canInterrupt: boolean;

            /** ChatView canChooseModel. */
            public canChooseModel: boolean;

            /** ChatView canBrowseFiles. */
            public canBrowseFiles: boolean;

            /** ChatView providerLabel. */
            public providerLabel: string;

            /** ChatView messageCount. */
            public messageCount: number;

            /** ChatView unconfirmed. */
            public unconfirmed?: (muster.app.IUnconfirmedSend|null);

            /** ChatView contentRevision. */
            public contentRevision: (number|Long);

            /** ChatView composerPlaceholder. */
            public composerPlaceholder: string;

            /** ChatView composerSuggestion. */
            public composerSuggestion: string;

            /** ChatView canCreateSideChat. */
            public canCreateSideChat: boolean;

            /** ChatView canEndSideChat. */
            public canEndSideChat: boolean;

            /** ChatView composerDisabledReason. */
            public composerDisabledReason: string;

            /** ChatView canComplete. */
            public canComplete: boolean;

            /** ChatView completing. */
            public completing: boolean;

            /** ChatView completionError. */
            public completionError: string;

            /** ChatView trace. */
            public trace: muster.app.ITraceSpan[];

            /** ChatView terminal. */
            public terminal?: (muster.app.ISessionTerminalView|null);

            /** ChatView codePreview. */
            public codePreview?: (muster.app.ICodePreview|null);

            /** ChatView codeRuns. */
            public codeRuns: muster.app.ICodeRunView[];

            /** ChatView codeError. */
            public codeError: string;

            /** ChatView hasNewer. */
            public hasNewer: boolean;

            /** ChatView compactWrapUpIds. */
            public compactWrapUpIds: string[];

            /** ChatView currentModel. */
            public currentModel: string;

            /** ChatView currentEffort. */
            public currentEffort: string;

            /** ChatView modelEditable. */
            public modelEditable: boolean;

            /** ChatView voice. */
            public voice?: (muster.app.IComposerVoiceView|null);

            /**
             * Creates a new ChatView instance using the specified properties.
             * @param [properties] Properties to set
             * @returns ChatView instance
             */
            public static create(properties?: muster.app.IChatView): muster.app.ChatView;

            /**
             * Encodes the specified ChatView message. Does not implicitly {@link muster.app.ChatView.verify|verify} messages.
             * @param message ChatView message or plain object to encode
             * @param [writer] Writer to encode to
             * @returns Writer
             */
            public static encode(message: muster.app.IChatView, writer?: $protobuf.Writer): $protobuf.Writer;

            /**
             * Decodes a ChatView message from the specified reader or buffer.
             * @param reader Reader or buffer to decode from
             * @param [length] Message length if known beforehand
             * @returns ChatView
             * @throws {Error} If the payload is not a reader or valid buffer
             * @throws {$protobuf.util.ProtocolError} If required fields are missing
             */
            public static decode(reader: ($protobuf.Reader|Uint8Array), length?: number): muster.app.ChatView;

            /**
             * Gets the default type url for ChatView
             * @param [typeUrlPrefix] your custom typeUrlPrefix(default "type.googleapis.com")
             * @returns The default type url
             */
            public static getTypeUrl(typeUrlPrefix?: string): string;
        }

        /** Properties of a ComposerVoiceView. */
        interface IComposerVoiceView {

            /** ComposerVoiceView available */
            available?: (boolean|null);

            /** ComposerVoiceView transcribing */
            transcribing?: (boolean|null);

            /** ComposerVoiceView transcriptId */
            transcriptId?: (string|null);

            /** ComposerVoiceView text */
            text?: (string|null);

            /** ComposerVoiceView error */
            error?: (string|null);
        }

        /** Represents a ComposerVoiceView. */
        class ComposerVoiceView implements IComposerVoiceView {

            /**
             * Constructs a new ComposerVoiceView.
             * @param [properties] Properties to set
             */
            constructor(properties?: muster.app.IComposerVoiceView);

            /** ComposerVoiceView available. */
            public available: boolean;

            /** ComposerVoiceView transcribing. */
            public transcribing: boolean;

            /** ComposerVoiceView transcriptId. */
            public transcriptId: string;

            /** ComposerVoiceView text. */
            public text: string;

            /** ComposerVoiceView error. */
            public error: string;

            /**
             * Creates a new ComposerVoiceView instance using the specified properties.
             * @param [properties] Properties to set
             * @returns ComposerVoiceView instance
             */
            public static create(properties?: muster.app.IComposerVoiceView): muster.app.ComposerVoiceView;

            /**
             * Encodes the specified ComposerVoiceView message. Does not implicitly {@link muster.app.ComposerVoiceView.verify|verify} messages.
             * @param message ComposerVoiceView message or plain object to encode
             * @param [writer] Writer to encode to
             * @returns Writer
             */
            public static encode(message: muster.app.IComposerVoiceView, writer?: $protobuf.Writer): $protobuf.Writer;

            /**
             * Decodes a ComposerVoiceView message from the specified reader or buffer.
             * @param reader Reader or buffer to decode from
             * @param [length] Message length if known beforehand
             * @returns ComposerVoiceView
             * @throws {Error} If the payload is not a reader or valid buffer
             * @throws {$protobuf.util.ProtocolError} If required fields are missing
             */
            public static decode(reader: ($protobuf.Reader|Uint8Array), length?: number): muster.app.ComposerVoiceView;

            /**
             * Gets the default type url for ComposerVoiceView
             * @param [typeUrlPrefix] your custom typeUrlPrefix(default "type.googleapis.com")
             * @returns The default type url
             */
            public static getTypeUrl(typeUrlPrefix?: string): string;
        }

        /** Properties of an UnconfirmedSend. */
        interface IUnconfirmedSend {

            /** UnconfirmedSend token */
            token?: (string|null);

            /** UnconfirmedSend message */
            message?: (string|null);
        }

        /** Represents an UnconfirmedSend. */
        class UnconfirmedSend implements IUnconfirmedSend {

            /**
             * Constructs a new UnconfirmedSend.
             * @param [properties] Properties to set
             */
            constructor(properties?: muster.app.IUnconfirmedSend);

            /** UnconfirmedSend token. */
            public token: string;

            /** UnconfirmedSend message. */
            public message: string;

            /**
             * Creates a new UnconfirmedSend instance using the specified properties.
             * @param [properties] Properties to set
             * @returns UnconfirmedSend instance
             */
            public static create(properties?: muster.app.IUnconfirmedSend): muster.app.UnconfirmedSend;

            /**
             * Encodes the specified UnconfirmedSend message. Does not implicitly {@link muster.app.UnconfirmedSend.verify|verify} messages.
             * @param message UnconfirmedSend message or plain object to encode
             * @param [writer] Writer to encode to
             * @returns Writer
             */
            public static encode(message: muster.app.IUnconfirmedSend, writer?: $protobuf.Writer): $protobuf.Writer;

            /**
             * Decodes an UnconfirmedSend message from the specified reader or buffer.
             * @param reader Reader or buffer to decode from
             * @param [length] Message length if known beforehand
             * @returns UnconfirmedSend
             * @throws {Error} If the payload is not a reader or valid buffer
             * @throws {$protobuf.util.ProtocolError} If required fields are missing
             */
            public static decode(reader: ($protobuf.Reader|Uint8Array), length?: number): muster.app.UnconfirmedSend;

            /**
             * Gets the default type url for UnconfirmedSend
             * @param [typeUrlPrefix] your custom typeUrlPrefix(default "type.googleapis.com")
             * @returns The default type url
             */
            public static getTypeUrl(typeUrlPrefix?: string): string;
        }

        /** Properties of a QueuedMessagesView. */
        interface IQueuedMessagesView {

            /** QueuedMessagesView messages */
            messages?: (muster.v1.IPendingInteraction[]|null);

            /** QueuedMessagesView submitting */
            submitting?: (boolean|null);

            /** QueuedMessagesView error */
            error?: (string|null);

            /** QueuedMessagesView outcomeUnknown */
            outcomeUnknown?: (boolean|null);
        }

        /** Represents a QueuedMessagesView. */
        class QueuedMessagesView implements IQueuedMessagesView {

            /**
             * Constructs a new QueuedMessagesView.
             * @param [properties] Properties to set
             */
            constructor(properties?: muster.app.IQueuedMessagesView);

            /** QueuedMessagesView messages. */
            public messages: muster.v1.IPendingInteraction[];

            /** QueuedMessagesView submitting. */
            public submitting: boolean;

            /** QueuedMessagesView error. */
            public error: string;

            /** QueuedMessagesView outcomeUnknown. */
            public outcomeUnknown: boolean;

            /**
             * Creates a new QueuedMessagesView instance using the specified properties.
             * @param [properties] Properties to set
             * @returns QueuedMessagesView instance
             */
            public static create(properties?: muster.app.IQueuedMessagesView): muster.app.QueuedMessagesView;

            /**
             * Encodes the specified QueuedMessagesView message. Does not implicitly {@link muster.app.QueuedMessagesView.verify|verify} messages.
             * @param message QueuedMessagesView message or plain object to encode
             * @param [writer] Writer to encode to
             * @returns Writer
             */
            public static encode(message: muster.app.IQueuedMessagesView, writer?: $protobuf.Writer): $protobuf.Writer;

            /**
             * Decodes a QueuedMessagesView message from the specified reader or buffer.
             * @param reader Reader or buffer to decode from
             * @param [length] Message length if known beforehand
             * @returns QueuedMessagesView
             * @throws {Error} If the payload is not a reader or valid buffer
             * @throws {$protobuf.util.ProtocolError} If required fields are missing
             */
            public static decode(reader: ($protobuf.Reader|Uint8Array), length?: number): muster.app.QueuedMessagesView;

            /**
             * Gets the default type url for QueuedMessagesView
             * @param [typeUrlPrefix] your custom typeUrlPrefix(default "type.googleapis.com")
             * @returns The default type url
             */
            public static getTypeUrl(typeUrlPrefix?: string): string;
        }

        /** Properties of a ChatBlock. */
        interface IChatBlock {

            /** ChatBlock id */
            id?: (string|null);

            /** ChatBlock kind */
            kind?: (string|null);

            /** ChatBlock message */
            message?: (muster.v1.IAgentMessage|null);

            /** ChatBlock activity */
            activity?: (muster.v1.IAgentMessage[]|null);

            /** ChatBlock completed */
            completed?: (boolean|null);

            /** ChatBlock activityRows */
            activityRows?: (muster.app.IChatActivityRow[]|null);

            /** ChatBlock children */
            children?: (muster.app.IChatBlock[]|null);

            /** ChatBlock title */
            title?: (string|null);

            /** ChatBlock defaultExpanded */
            defaultExpanded?: (boolean|null);

            /** ChatBlock diffs */
            diffs?: (muster.app.IChatDiffFile[]|null);

            /** ChatBlock parts */
            parts?: (muster.app.IMessagePart[]|null);

            /** ChatBlock details */
            details?: (string|null);

            /** ChatBlock detailsError */
            detailsError?: (string|null);
        }

        /** Represents a ChatBlock. */
        class ChatBlock implements IChatBlock {

            /**
             * Constructs a new ChatBlock.
             * @param [properties] Properties to set
             */
            constructor(properties?: muster.app.IChatBlock);

            /** ChatBlock id. */
            public id: string;

            /** ChatBlock kind. */
            public kind: string;

            /** ChatBlock message. */
            public message?: (muster.v1.IAgentMessage|null);

            /** ChatBlock activity. */
            public activity: muster.v1.IAgentMessage[];

            /** ChatBlock completed. */
            public completed: boolean;

            /** ChatBlock activityRows. */
            public activityRows: muster.app.IChatActivityRow[];

            /** ChatBlock children. */
            public children: muster.app.IChatBlock[];

            /** ChatBlock title. */
            public title: string;

            /** ChatBlock defaultExpanded. */
            public defaultExpanded: boolean;

            /** ChatBlock diffs. */
            public diffs: muster.app.IChatDiffFile[];

            /** ChatBlock parts. */
            public parts: muster.app.IMessagePart[];

            /** ChatBlock details. */
            public details: string;

            /** ChatBlock detailsError. */
            public detailsError: string;

            /**
             * Creates a new ChatBlock instance using the specified properties.
             * @param [properties] Properties to set
             * @returns ChatBlock instance
             */
            public static create(properties?: muster.app.IChatBlock): muster.app.ChatBlock;

            /**
             * Encodes the specified ChatBlock message. Does not implicitly {@link muster.app.ChatBlock.verify|verify} messages.
             * @param message ChatBlock message or plain object to encode
             * @param [writer] Writer to encode to
             * @returns Writer
             */
            public static encode(message: muster.app.IChatBlock, writer?: $protobuf.Writer): $protobuf.Writer;

            /**
             * Decodes a ChatBlock message from the specified reader or buffer.
             * @param reader Reader or buffer to decode from
             * @param [length] Message length if known beforehand
             * @returns ChatBlock
             * @throws {Error} If the payload is not a reader or valid buffer
             * @throws {$protobuf.util.ProtocolError} If required fields are missing
             */
            public static decode(reader: ($protobuf.Reader|Uint8Array), length?: number): muster.app.ChatBlock;

            /**
             * Gets the default type url for ChatBlock
             * @param [typeUrlPrefix] your custom typeUrlPrefix(default "type.googleapis.com")
             * @returns The default type url
             */
            public static getTypeUrl(typeUrlPrefix?: string): string;
        }

        /** Properties of a ChatActivityRow. */
        interface IChatActivityRow {

            /** ChatActivityRow id */
            id?: (string|null);

            /** ChatActivityRow title */
            title?: (string|null);

            /** ChatActivityRow detail */
            detail?: (string|null);

            /** ChatActivityRow category */
            category?: (string|null);

            /** ChatActivityRow toolName */
            toolName?: (string|null);

            /** ChatActivityRow isResult */
            isResult?: (boolean|null);

            /** ChatActivityRow output */
            output?: (string|null);

            /** ChatActivityRow status */
            status?: (string|null);
        }

        /** Represents a ChatActivityRow. */
        class ChatActivityRow implements IChatActivityRow {

            /**
             * Constructs a new ChatActivityRow.
             * @param [properties] Properties to set
             */
            constructor(properties?: muster.app.IChatActivityRow);

            /** ChatActivityRow id. */
            public id: string;

            /** ChatActivityRow title. */
            public title: string;

            /** ChatActivityRow detail. */
            public detail: string;

            /** ChatActivityRow category. */
            public category: string;

            /** ChatActivityRow toolName. */
            public toolName: string;

            /** ChatActivityRow isResult. */
            public isResult: boolean;

            /** ChatActivityRow output. */
            public output: string;

            /** ChatActivityRow status. */
            public status: string;

            /**
             * Creates a new ChatActivityRow instance using the specified properties.
             * @param [properties] Properties to set
             * @returns ChatActivityRow instance
             */
            public static create(properties?: muster.app.IChatActivityRow): muster.app.ChatActivityRow;

            /**
             * Encodes the specified ChatActivityRow message. Does not implicitly {@link muster.app.ChatActivityRow.verify|verify} messages.
             * @param message ChatActivityRow message or plain object to encode
             * @param [writer] Writer to encode to
             * @returns Writer
             */
            public static encode(message: muster.app.IChatActivityRow, writer?: $protobuf.Writer): $protobuf.Writer;

            /**
             * Decodes a ChatActivityRow message from the specified reader or buffer.
             * @param reader Reader or buffer to decode from
             * @param [length] Message length if known beforehand
             * @returns ChatActivityRow
             * @throws {Error} If the payload is not a reader or valid buffer
             * @throws {$protobuf.util.ProtocolError} If required fields are missing
             */
            public static decode(reader: ($protobuf.Reader|Uint8Array), length?: number): muster.app.ChatActivityRow;

            /**
             * Gets the default type url for ChatActivityRow
             * @param [typeUrlPrefix] your custom typeUrlPrefix(default "type.googleapis.com")
             * @returns The default type url
             */
            public static getTypeUrl(typeUrlPrefix?: string): string;
        }

        /** Properties of a ChatDiffFile. */
        interface IChatDiffFile {

            /** ChatDiffFile id */
            id?: (string|null);

            /** ChatDiffFile path */
            path?: (string|null);

            /** ChatDiffFile added */
            added?: (number|null);

            /** ChatDiffFile removed */
            removed?: (number|null);

            /** ChatDiffFile lines */
            lines?: (muster.app.IChatDiffLine[]|null);

            /** ChatDiffFile patch */
            patch?: (string|null);

            /** ChatDiffFile truncated */
            truncated?: (boolean|null);
        }

        /** Represents a ChatDiffFile. */
        class ChatDiffFile implements IChatDiffFile {

            /**
             * Constructs a new ChatDiffFile.
             * @param [properties] Properties to set
             */
            constructor(properties?: muster.app.IChatDiffFile);

            /** ChatDiffFile id. */
            public id: string;

            /** ChatDiffFile path. */
            public path: string;

            /** ChatDiffFile added. */
            public added: number;

            /** ChatDiffFile removed. */
            public removed: number;

            /** ChatDiffFile lines. */
            public lines: muster.app.IChatDiffLine[];

            /** ChatDiffFile patch. */
            public patch: string;

            /** ChatDiffFile truncated. */
            public truncated: boolean;

            /**
             * Creates a new ChatDiffFile instance using the specified properties.
             * @param [properties] Properties to set
             * @returns ChatDiffFile instance
             */
            public static create(properties?: muster.app.IChatDiffFile): muster.app.ChatDiffFile;

            /**
             * Encodes the specified ChatDiffFile message. Does not implicitly {@link muster.app.ChatDiffFile.verify|verify} messages.
             * @param message ChatDiffFile message or plain object to encode
             * @param [writer] Writer to encode to
             * @returns Writer
             */
            public static encode(message: muster.app.IChatDiffFile, writer?: $protobuf.Writer): $protobuf.Writer;

            /**
             * Decodes a ChatDiffFile message from the specified reader or buffer.
             * @param reader Reader or buffer to decode from
             * @param [length] Message length if known beforehand
             * @returns ChatDiffFile
             * @throws {Error} If the payload is not a reader or valid buffer
             * @throws {$protobuf.util.ProtocolError} If required fields are missing
             */
            public static decode(reader: ($protobuf.Reader|Uint8Array), length?: number): muster.app.ChatDiffFile;

            /**
             * Gets the default type url for ChatDiffFile
             * @param [typeUrlPrefix] your custom typeUrlPrefix(default "type.googleapis.com")
             * @returns The default type url
             */
            public static getTypeUrl(typeUrlPrefix?: string): string;
        }

        /** Properties of a ChatDiffLine. */
        interface IChatDiffLine {

            /** ChatDiffLine kind */
            kind?: (string|null);

            /** ChatDiffLine text */
            text?: (string|null);

            /** ChatDiffLine oldLine */
            oldLine?: (number|null);

            /** ChatDiffLine newLine */
            newLine?: (number|null);
        }

        /** Represents a ChatDiffLine. */
        class ChatDiffLine implements IChatDiffLine {

            /**
             * Constructs a new ChatDiffLine.
             * @param [properties] Properties to set
             */
            constructor(properties?: muster.app.IChatDiffLine);

            /** ChatDiffLine kind. */
            public kind: string;

            /** ChatDiffLine text. */
            public text: string;

            /** ChatDiffLine oldLine. */
            public oldLine: number;

            /** ChatDiffLine newLine. */
            public newLine: number;

            /**
             * Creates a new ChatDiffLine instance using the specified properties.
             * @param [properties] Properties to set
             * @returns ChatDiffLine instance
             */
            public static create(properties?: muster.app.IChatDiffLine): muster.app.ChatDiffLine;

            /**
             * Encodes the specified ChatDiffLine message. Does not implicitly {@link muster.app.ChatDiffLine.verify|verify} messages.
             * @param message ChatDiffLine message or plain object to encode
             * @param [writer] Writer to encode to
             * @returns Writer
             */
            public static encode(message: muster.app.IChatDiffLine, writer?: $protobuf.Writer): $protobuf.Writer;

            /**
             * Decodes a ChatDiffLine message from the specified reader or buffer.
             * @param reader Reader or buffer to decode from
             * @param [length] Message length if known beforehand
             * @returns ChatDiffLine
             * @throws {Error} If the payload is not a reader or valid buffer
             * @throws {$protobuf.util.ProtocolError} If required fields are missing
             */
            public static decode(reader: ($protobuf.Reader|Uint8Array), length?: number): muster.app.ChatDiffLine;

            /**
             * Gets the default type url for ChatDiffLine
             * @param [typeUrlPrefix] your custom typeUrlPrefix(default "type.googleapis.com")
             * @returns The default type url
             */
            public static getTypeUrl(typeUrlPrefix?: string): string;
        }

        /** Properties of a TerminalsView. */
        interface ITerminalsView {

            /** TerminalsView deviceId */
            deviceId?: (string|null);

            /** TerminalsView sessions */
            sessions?: (muster.v1.ITerminalSession[]|null);

            /** TerminalsView sshAvailable */
            sshAvailable?: (boolean|null);

            /** TerminalsView loading */
            loading?: (boolean|null);

            /** TerminalsView errors */
            errors?: (string[]|null);

            /** TerminalsView canCreate */
            canCreate?: (boolean|null);

            /** TerminalsView sources */
            sources?: (muster.v1.ITerminalSource[]|null);

            /** TerminalsView authorization */
            authorization?: (muster.app.ITerminalAuthorizationView|null);
        }

        /** Represents a TerminalsView. */
        class TerminalsView implements ITerminalsView {

            /**
             * Constructs a new TerminalsView.
             * @param [properties] Properties to set
             */
            constructor(properties?: muster.app.ITerminalsView);

            /** TerminalsView deviceId. */
            public deviceId: string;

            /** TerminalsView sessions. */
            public sessions: muster.v1.ITerminalSession[];

            /** TerminalsView sshAvailable. */
            public sshAvailable: boolean;

            /** TerminalsView loading. */
            public loading: boolean;

            /** TerminalsView errors. */
            public errors: string[];

            /** TerminalsView canCreate. */
            public canCreate: boolean;

            /** TerminalsView sources. */
            public sources: muster.v1.ITerminalSource[];

            /** TerminalsView authorization. */
            public authorization?: (muster.app.ITerminalAuthorizationView|null);

            /**
             * Creates a new TerminalsView instance using the specified properties.
             * @param [properties] Properties to set
             * @returns TerminalsView instance
             */
            public static create(properties?: muster.app.ITerminalsView): muster.app.TerminalsView;

            /**
             * Encodes the specified TerminalsView message. Does not implicitly {@link muster.app.TerminalsView.verify|verify} messages.
             * @param message TerminalsView message or plain object to encode
             * @param [writer] Writer to encode to
             * @returns Writer
             */
            public static encode(message: muster.app.ITerminalsView, writer?: $protobuf.Writer): $protobuf.Writer;

            /**
             * Decodes a TerminalsView message from the specified reader or buffer.
             * @param reader Reader or buffer to decode from
             * @param [length] Message length if known beforehand
             * @returns TerminalsView
             * @throws {Error} If the payload is not a reader or valid buffer
             * @throws {$protobuf.util.ProtocolError} If required fields are missing
             */
            public static decode(reader: ($protobuf.Reader|Uint8Array), length?: number): muster.app.TerminalsView;

            /**
             * Gets the default type url for TerminalsView
             * @param [typeUrlPrefix] your custom typeUrlPrefix(default "type.googleapis.com")
             * @returns The default type url
             */
            public static getTypeUrl(typeUrlPrefix?: string): string;
        }

        /** Properties of a TerminalAuthorizationView. */
        interface ITerminalAuthorizationView {

            /** TerminalAuthorizationView app */
            app?: (string|null);

            /** TerminalAuthorizationView ready */
            ready?: (boolean|null);

            /** TerminalAuthorizationView message */
            message?: (string|null);

            /** TerminalAuthorizationView busy */
            busy?: (boolean|null);
        }

        /** Represents a TerminalAuthorizationView. */
        class TerminalAuthorizationView implements ITerminalAuthorizationView {

            /**
             * Constructs a new TerminalAuthorizationView.
             * @param [properties] Properties to set
             */
            constructor(properties?: muster.app.ITerminalAuthorizationView);

            /** TerminalAuthorizationView app. */
            public app: string;

            /** TerminalAuthorizationView ready. */
            public ready: boolean;

            /** TerminalAuthorizationView message. */
            public message: string;

            /** TerminalAuthorizationView busy. */
            public busy: boolean;

            /**
             * Creates a new TerminalAuthorizationView instance using the specified properties.
             * @param [properties] Properties to set
             * @returns TerminalAuthorizationView instance
             */
            public static create(properties?: muster.app.ITerminalAuthorizationView): muster.app.TerminalAuthorizationView;

            /**
             * Encodes the specified TerminalAuthorizationView message. Does not implicitly {@link muster.app.TerminalAuthorizationView.verify|verify} messages.
             * @param message TerminalAuthorizationView message or plain object to encode
             * @param [writer] Writer to encode to
             * @returns Writer
             */
            public static encode(message: muster.app.ITerminalAuthorizationView, writer?: $protobuf.Writer): $protobuf.Writer;

            /**
             * Decodes a TerminalAuthorizationView message from the specified reader or buffer.
             * @param reader Reader or buffer to decode from
             * @param [length] Message length if known beforehand
             * @returns TerminalAuthorizationView
             * @throws {Error} If the payload is not a reader or valid buffer
             * @throws {$protobuf.util.ProtocolError} If required fields are missing
             */
            public static decode(reader: ($protobuf.Reader|Uint8Array), length?: number): muster.app.TerminalAuthorizationView;

            /**
             * Gets the default type url for TerminalAuthorizationView
             * @param [typeUrlPrefix] your custom typeUrlPrefix(default "type.googleapis.com")
             * @returns The default type url
             */
            public static getTypeUrl(typeUrlPrefix?: string): string;
        }

        /** Properties of a TerminalView. */
        interface ITerminalView {

            /** TerminalView deviceId */
            deviceId?: (string|null);

            /** TerminalView session */
            session?: (string|null);

            /** TerminalView source */
            source?: (string|null);

            /** TerminalView cols */
            cols?: (number|null);

            /** TerminalView rows */
            rows?: (number|null);

            /** TerminalView lines */
            lines?: (muster.v1.ITerminalLine[]|null);

            /** TerminalView cursorX */
            cursorX?: (number|null);

            /** TerminalView cursorY */
            cursorY?: (number|null);

            /** TerminalView ended */
            ended?: (boolean|null);

            /** TerminalView status */
            status?: (string|null);

            /** TerminalView resizable */
            resizable?: (boolean|null);

            /** TerminalView canPaste */
            canPaste?: (boolean|null);

            /** TerminalView desktopAttachCommand */
            desktopAttachCommand?: (string|null);

            /** TerminalView iterm2AttachCommand */
            iterm2AttachCommand?: (string|null);

            /** TerminalView nativeSources */
            nativeSources?: (muster.v1.ITerminalSource[]|null);

            /** TerminalView theme */
            theme?: (muster.v1.ITerminalTheme|null);

            /** TerminalView cursorHidden */
            cursorHidden?: (boolean|null);
        }

        /** Represents a TerminalView. */
        class TerminalView implements ITerminalView {

            /**
             * Constructs a new TerminalView.
             * @param [properties] Properties to set
             */
            constructor(properties?: muster.app.ITerminalView);

            /** TerminalView deviceId. */
            public deviceId: string;

            /** TerminalView session. */
            public session: string;

            /** TerminalView source. */
            public source: string;

            /** TerminalView cols. */
            public cols: number;

            /** TerminalView rows. */
            public rows: number;

            /** TerminalView lines. */
            public lines: muster.v1.ITerminalLine[];

            /** TerminalView cursorX. */
            public cursorX: number;

            /** TerminalView cursorY. */
            public cursorY: number;

            /** TerminalView ended. */
            public ended: boolean;

            /** TerminalView status. */
            public status: string;

            /** TerminalView resizable. */
            public resizable: boolean;

            /** TerminalView canPaste. */
            public canPaste: boolean;

            /** TerminalView desktopAttachCommand. */
            public desktopAttachCommand: string;

            /** TerminalView iterm2AttachCommand. */
            public iterm2AttachCommand: string;

            /** TerminalView nativeSources. */
            public nativeSources: muster.v1.ITerminalSource[];

            /** TerminalView theme. */
            public theme?: (muster.v1.ITerminalTheme|null);

            /** TerminalView cursorHidden. */
            public cursorHidden: boolean;

            /**
             * Creates a new TerminalView instance using the specified properties.
             * @param [properties] Properties to set
             * @returns TerminalView instance
             */
            public static create(properties?: muster.app.ITerminalView): muster.app.TerminalView;

            /**
             * Encodes the specified TerminalView message. Does not implicitly {@link muster.app.TerminalView.verify|verify} messages.
             * @param message TerminalView message or plain object to encode
             * @param [writer] Writer to encode to
             * @returns Writer
             */
            public static encode(message: muster.app.ITerminalView, writer?: $protobuf.Writer): $protobuf.Writer;

            /**
             * Decodes a TerminalView message from the specified reader or buffer.
             * @param reader Reader or buffer to decode from
             * @param [length] Message length if known beforehand
             * @returns TerminalView
             * @throws {Error} If the payload is not a reader or valid buffer
             * @throws {$protobuf.util.ProtocolError} If required fields are missing
             */
            public static decode(reader: ($protobuf.Reader|Uint8Array), length?: number): muster.app.TerminalView;

            /**
             * Gets the default type url for TerminalView
             * @param [typeUrlPrefix] your custom typeUrlPrefix(default "type.googleapis.com")
             * @returns The default type url
             */
            public static getTypeUrl(typeUrlPrefix?: string): string;
        }

        /** Properties of a FilesView. */
        interface IFilesView {

            /** FilesView deviceId */
            deviceId?: (string|null);

            /** FilesView session */
            session?: (string|null);

            /** FilesView path */
            path?: (string|null);

            /** FilesView entries */
            entries?: (muster.v1.IFileEntry[]|null);

            /** FilesView loading */
            loading?: (boolean|null);
        }

        /** Represents a FilesView. */
        class FilesView implements IFilesView {

            /**
             * Constructs a new FilesView.
             * @param [properties] Properties to set
             */
            constructor(properties?: muster.app.IFilesView);

            /** FilesView deviceId. */
            public deviceId: string;

            /** FilesView session. */
            public session: string;

            /** FilesView path. */
            public path: string;

            /** FilesView entries. */
            public entries: muster.v1.IFileEntry[];

            /** FilesView loading. */
            public loading: boolean;

            /**
             * Creates a new FilesView instance using the specified properties.
             * @param [properties] Properties to set
             * @returns FilesView instance
             */
            public static create(properties?: muster.app.IFilesView): muster.app.FilesView;

            /**
             * Encodes the specified FilesView message. Does not implicitly {@link muster.app.FilesView.verify|verify} messages.
             * @param message FilesView message or plain object to encode
             * @param [writer] Writer to encode to
             * @returns Writer
             */
            public static encode(message: muster.app.IFilesView, writer?: $protobuf.Writer): $protobuf.Writer;

            /**
             * Decodes a FilesView message from the specified reader or buffer.
             * @param reader Reader or buffer to decode from
             * @param [length] Message length if known beforehand
             * @returns FilesView
             * @throws {Error} If the payload is not a reader or valid buffer
             * @throws {$protobuf.util.ProtocolError} If required fields are missing
             */
            public static decode(reader: ($protobuf.Reader|Uint8Array), length?: number): muster.app.FilesView;

            /**
             * Gets the default type url for FilesView
             * @param [typeUrlPrefix] your custom typeUrlPrefix(default "type.googleapis.com")
             * @returns The default type url
             */
            public static getTypeUrl(typeUrlPrefix?: string): string;
        }

        /** Properties of a FileView. */
        interface IFileView {

            /** FileView deviceId */
            deviceId?: (string|null);

            /** FileView session */
            session?: (string|null);

            /** FileView path */
            path?: (string|null);

            /** FileView content */
            content?: (Uint8Array|null);

            /** FileView truncated */
            truncated?: (boolean|null);

            /** FileView loading */
            loading?: (boolean|null);

            /** FileView isDiff */
            isDiff?: (boolean|null);

            /** FileView currentPath */
            currentPath?: (string|null);

            /** FileView error */
            error?: (string|null);
        }

        /** Represents a FileView. */
        class FileView implements IFileView {

            /**
             * Constructs a new FileView.
             * @param [properties] Properties to set
             */
            constructor(properties?: muster.app.IFileView);

            /** FileView deviceId. */
            public deviceId: string;

            /** FileView session. */
            public session: string;

            /** FileView path. */
            public path: string;

            /** FileView content. */
            public content: Uint8Array;

            /** FileView truncated. */
            public truncated: boolean;

            /** FileView loading. */
            public loading: boolean;

            /** FileView isDiff. */
            public isDiff: boolean;

            /** FileView currentPath. */
            public currentPath: string;

            /** FileView error. */
            public error: string;

            /**
             * Creates a new FileView instance using the specified properties.
             * @param [properties] Properties to set
             * @returns FileView instance
             */
            public static create(properties?: muster.app.IFileView): muster.app.FileView;

            /**
             * Encodes the specified FileView message. Does not implicitly {@link muster.app.FileView.verify|verify} messages.
             * @param message FileView message or plain object to encode
             * @param [writer] Writer to encode to
             * @returns Writer
             */
            public static encode(message: muster.app.IFileView, writer?: $protobuf.Writer): $protobuf.Writer;

            /**
             * Decodes a FileView message from the specified reader or buffer.
             * @param reader Reader or buffer to decode from
             * @param [length] Message length if known beforehand
             * @returns FileView
             * @throws {Error} If the payload is not a reader or valid buffer
             * @throws {$protobuf.util.ProtocolError} If required fields are missing
             */
            public static decode(reader: ($protobuf.Reader|Uint8Array), length?: number): muster.app.FileView;

            /**
             * Gets the default type url for FileView
             * @param [typeUrlPrefix] your custom typeUrlPrefix(default "type.googleapis.com")
             * @returns The default type url
             */
            public static getTypeUrl(typeUrlPrefix?: string): string;
        }

        /** Properties of a GitView. */
        interface IGitView {

            /** GitView deviceId */
            deviceId?: (string|null);

            /** GitView session */
            session?: (string|null);

            /** GitView commits */
            commits?: (muster.v1.IGitCommit[]|null);

            /** GitView diffCommit */
            diffCommit?: (string|null);

            /** GitView diff */
            diff?: (string|null);

            /** GitView loading */
            loading?: (boolean|null);
        }

        /** Represents a GitView. */
        class GitView implements IGitView {

            /**
             * Constructs a new GitView.
             * @param [properties] Properties to set
             */
            constructor(properties?: muster.app.IGitView);

            /** GitView deviceId. */
            public deviceId: string;

            /** GitView session. */
            public session: string;

            /** GitView commits. */
            public commits: muster.v1.IGitCommit[];

            /** GitView diffCommit. */
            public diffCommit: string;

            /** GitView diff. */
            public diff: string;

            /** GitView loading. */
            public loading: boolean;

            /**
             * Creates a new GitView instance using the specified properties.
             * @param [properties] Properties to set
             * @returns GitView instance
             */
            public static create(properties?: muster.app.IGitView): muster.app.GitView;

            /**
             * Encodes the specified GitView message. Does not implicitly {@link muster.app.GitView.verify|verify} messages.
             * @param message GitView message or plain object to encode
             * @param [writer] Writer to encode to
             * @returns Writer
             */
            public static encode(message: muster.app.IGitView, writer?: $protobuf.Writer): $protobuf.Writer;

            /**
             * Decodes a GitView message from the specified reader or buffer.
             * @param reader Reader or buffer to decode from
             * @param [length] Message length if known beforehand
             * @returns GitView
             * @throws {Error} If the payload is not a reader or valid buffer
             * @throws {$protobuf.util.ProtocolError} If required fields are missing
             */
            public static decode(reader: ($protobuf.Reader|Uint8Array), length?: number): muster.app.GitView;

            /**
             * Gets the default type url for GitView
             * @param [typeUrlPrefix] your custom typeUrlPrefix(default "type.googleapis.com")
             * @returns The default type url
             */
            public static getTypeUrl(typeUrlPrefix?: string): string;
        }

        /** Properties of an OpenBrowser. */
        interface IOpenBrowser {

            /** OpenBrowser device */
            device?: (string|null);

            /** OpenBrowser draft */
            draft?: (string|null);
        }

        /** Represents an OpenBrowser. */
        class OpenBrowser implements IOpenBrowser {

            /**
             * Constructs a new OpenBrowser.
             * @param [properties] Properties to set
             */
            constructor(properties?: muster.app.IOpenBrowser);

            /** OpenBrowser device. */
            public device: string;

            /** OpenBrowser draft. */
            public draft: string;

            /**
             * Creates a new OpenBrowser instance using the specified properties.
             * @param [properties] Properties to set
             * @returns OpenBrowser instance
             */
            public static create(properties?: muster.app.IOpenBrowser): muster.app.OpenBrowser;

            /**
             * Encodes the specified OpenBrowser message. Does not implicitly {@link muster.app.OpenBrowser.verify|verify} messages.
             * @param message OpenBrowser message or plain object to encode
             * @param [writer] Writer to encode to
             * @returns Writer
             */
            public static encode(message: muster.app.IOpenBrowser, writer?: $protobuf.Writer): $protobuf.Writer;

            /**
             * Decodes an OpenBrowser message from the specified reader or buffer.
             * @param reader Reader or buffer to decode from
             * @param [length] Message length if known beforehand
             * @returns OpenBrowser
             * @throws {Error} If the payload is not a reader or valid buffer
             * @throws {$protobuf.util.ProtocolError} If required fields are missing
             */
            public static decode(reader: ($protobuf.Reader|Uint8Array), length?: number): muster.app.OpenBrowser;

            /**
             * Gets the default type url for OpenBrowser
             * @param [typeUrlPrefix] your custom typeUrlPrefix(default "type.googleapis.com")
             * @returns The default type url
             */
            public static getTypeUrl(typeUrlPrefix?: string): string;
        }

        /** Properties of a BrowserSetup. */
        interface IBrowserSetup {

            /** BrowserSetup install */
            install?: (boolean|null);
        }

        /** Represents a BrowserSetup. */
        class BrowserSetup implements IBrowserSetup {

            /**
             * Constructs a new BrowserSetup.
             * @param [properties] Properties to set
             */
            constructor(properties?: muster.app.IBrowserSetup);

            /** BrowserSetup install. */
            public install: boolean;

            /**
             * Creates a new BrowserSetup instance using the specified properties.
             * @param [properties] Properties to set
             * @returns BrowserSetup instance
             */
            public static create(properties?: muster.app.IBrowserSetup): muster.app.BrowserSetup;

            /**
             * Encodes the specified BrowserSetup message. Does not implicitly {@link muster.app.BrowserSetup.verify|verify} messages.
             * @param message BrowserSetup message or plain object to encode
             * @param [writer] Writer to encode to
             * @returns Writer
             */
            public static encode(message: muster.app.IBrowserSetup, writer?: $protobuf.Writer): $protobuf.Writer;

            /**
             * Decodes a BrowserSetup message from the specified reader or buffer.
             * @param reader Reader or buffer to decode from
             * @param [length] Message length if known beforehand
             * @returns BrowserSetup
             * @throws {Error} If the payload is not a reader or valid buffer
             * @throws {$protobuf.util.ProtocolError} If required fields are missing
             */
            public static decode(reader: ($protobuf.Reader|Uint8Array), length?: number): muster.app.BrowserSetup;

            /**
             * Gets the default type url for BrowserSetup
             * @param [typeUrlPrefix] your custom typeUrlPrefix(default "type.googleapis.com")
             * @returns The default type url
             */
            public static getTypeUrl(typeUrlPrefix?: string): string;
        }

        /** Properties of a BrowserRun. */
        interface IBrowserRun {

            /** BrowserRun json */
            json?: (string|null);
        }

        /** Represents a BrowserRun. */
        class BrowserRun implements IBrowserRun {

            /**
             * Constructs a new BrowserRun.
             * @param [properties] Properties to set
             */
            constructor(properties?: muster.app.IBrowserRun);

            /** BrowserRun json. */
            public json: string;

            /**
             * Creates a new BrowserRun instance using the specified properties.
             * @param [properties] Properties to set
             * @returns BrowserRun instance
             */
            public static create(properties?: muster.app.IBrowserRun): muster.app.BrowserRun;

            /**
             * Encodes the specified BrowserRun message. Does not implicitly {@link muster.app.BrowserRun.verify|verify} messages.
             * @param message BrowserRun message or plain object to encode
             * @param [writer] Writer to encode to
             * @returns Writer
             */
            public static encode(message: muster.app.IBrowserRun, writer?: $protobuf.Writer): $protobuf.Writer;

            /**
             * Decodes a BrowserRun message from the specified reader or buffer.
             * @param reader Reader or buffer to decode from
             * @param [length] Message length if known beforehand
             * @returns BrowserRun
             * @throws {Error} If the payload is not a reader or valid buffer
             * @throws {$protobuf.util.ProtocolError} If required fields are missing
             */
            public static decode(reader: ($protobuf.Reader|Uint8Array), length?: number): muster.app.BrowserRun;

            /**
             * Gets the default type url for BrowserRun
             * @param [typeUrlPrefix] your custom typeUrlPrefix(default "type.googleapis.com")
             * @returns The default type url
             */
            public static getTypeUrl(typeUrlPrefix?: string): string;
        }

        /** Properties of a BrowserView. */
        interface IBrowserView {

            /** BrowserView device */
            device?: (string|null);

            /** BrowserView local */
            local?: (boolean|null);

            /** BrowserView draft */
            draft?: (string|null);

            /** BrowserView result */
            result?: (string|null);

            /** BrowserView status */
            status?: (muster.v1.IBrowserStatus|null);

            /** BrowserView busy */
            busy?: (boolean|null);
        }

        /** Represents a BrowserView. */
        class BrowserView implements IBrowserView {

            /**
             * Constructs a new BrowserView.
             * @param [properties] Properties to set
             */
            constructor(properties?: muster.app.IBrowserView);

            /** BrowserView device. */
            public device: string;

            /** BrowserView local. */
            public local: boolean;

            /** BrowserView draft. */
            public draft: string;

            /** BrowserView result. */
            public result: string;

            /** BrowserView status. */
            public status?: (muster.v1.IBrowserStatus|null);

            /** BrowserView busy. */
            public busy: boolean;

            /**
             * Creates a new BrowserView instance using the specified properties.
             * @param [properties] Properties to set
             * @returns BrowserView instance
             */
            public static create(properties?: muster.app.IBrowserView): muster.app.BrowserView;

            /**
             * Encodes the specified BrowserView message. Does not implicitly {@link muster.app.BrowserView.verify|verify} messages.
             * @param message BrowserView message or plain object to encode
             * @param [writer] Writer to encode to
             * @returns Writer
             */
            public static encode(message: muster.app.IBrowserView, writer?: $protobuf.Writer): $protobuf.Writer;

            /**
             * Decodes a BrowserView message from the specified reader or buffer.
             * @param reader Reader or buffer to decode from
             * @param [length] Message length if known beforehand
             * @returns BrowserView
             * @throws {Error} If the payload is not a reader or valid buffer
             * @throws {$protobuf.util.ProtocolError} If required fields are missing
             */
            public static decode(reader: ($protobuf.Reader|Uint8Array), length?: number): muster.app.BrowserView;

            /**
             * Gets the default type url for BrowserView
             * @param [typeUrlPrefix] your custom typeUrlPrefix(default "type.googleapis.com")
             * @returns The default type url
             */
            public static getTypeUrl(typeUrlPrefix?: string): string;
        }

        /** Properties of a TraceSpan. */
        interface ITraceSpan {

            /** TraceSpan id */
            id?: (string|null);

            /** TraceSpan kind */
            kind?: (string|null);

            /** TraceSpan title */
            title?: (string|null);

            /** TraceSpan detail */
            detail?: (string|null);

            /** TraceSpan status */
            status?: (string|null);

            /** TraceSpan startedUnix */
            startedUnix?: (number|Long|null);

            /** TraceSpan endedUnix */
            endedUnix?: (number|Long|null);

            /** TraceSpan durationKnown */
            durationKnown?: (boolean|null);

            /** TraceSpan durationSeconds */
            durationSeconds?: (number|Long|null);
        }

        /** Represents a TraceSpan. */
        class TraceSpan implements ITraceSpan {

            /**
             * Constructs a new TraceSpan.
             * @param [properties] Properties to set
             */
            constructor(properties?: muster.app.ITraceSpan);

            /** TraceSpan id. */
            public id: string;

            /** TraceSpan kind. */
            public kind: string;

            /** TraceSpan title. */
            public title: string;

            /** TraceSpan detail. */
            public detail: string;

            /** TraceSpan status. */
            public status: string;

            /** TraceSpan startedUnix. */
            public startedUnix: (number|Long);

            /** TraceSpan endedUnix. */
            public endedUnix: (number|Long);

            /** TraceSpan durationKnown. */
            public durationKnown: boolean;

            /** TraceSpan durationSeconds. */
            public durationSeconds: (number|Long);

            /**
             * Creates a new TraceSpan instance using the specified properties.
             * @param [properties] Properties to set
             * @returns TraceSpan instance
             */
            public static create(properties?: muster.app.ITraceSpan): muster.app.TraceSpan;

            /**
             * Encodes the specified TraceSpan message. Does not implicitly {@link muster.app.TraceSpan.verify|verify} messages.
             * @param message TraceSpan message or plain object to encode
             * @param [writer] Writer to encode to
             * @returns Writer
             */
            public static encode(message: muster.app.ITraceSpan, writer?: $protobuf.Writer): $protobuf.Writer;

            /**
             * Decodes a TraceSpan message from the specified reader or buffer.
             * @param reader Reader or buffer to decode from
             * @param [length] Message length if known beforehand
             * @returns TraceSpan
             * @throws {Error} If the payload is not a reader or valid buffer
             * @throws {$protobuf.util.ProtocolError} If required fields are missing
             */
            public static decode(reader: ($protobuf.Reader|Uint8Array), length?: number): muster.app.TraceSpan;

            /**
             * Gets the default type url for TraceSpan
             * @param [typeUrlPrefix] your custom typeUrlPrefix(default "type.googleapis.com")
             * @returns The default type url
             */
            public static getTypeUrl(typeUrlPrefix?: string): string;
        }

        /** Properties of a SessionTerminalAction. */
        interface ISessionTerminalAction {

            /** SessionTerminalAction action */
            action?: (muster.app.SessionTerminalAction.Action|null);
        }

        /** Represents a SessionTerminalAction. */
        class SessionTerminalAction implements ISessionTerminalAction {

            /**
             * Constructs a new SessionTerminalAction.
             * @param [properties] Properties to set
             */
            constructor(properties?: muster.app.ISessionTerminalAction);

            /** SessionTerminalAction action. */
            public action: muster.app.SessionTerminalAction.Action;

            /**
             * Creates a new SessionTerminalAction instance using the specified properties.
             * @param [properties] Properties to set
             * @returns SessionTerminalAction instance
             */
            public static create(properties?: muster.app.ISessionTerminalAction): muster.app.SessionTerminalAction;

            /**
             * Encodes the specified SessionTerminalAction message. Does not implicitly {@link muster.app.SessionTerminalAction.verify|verify} messages.
             * @param message SessionTerminalAction message or plain object to encode
             * @param [writer] Writer to encode to
             * @returns Writer
             */
            public static encode(message: muster.app.ISessionTerminalAction, writer?: $protobuf.Writer): $protobuf.Writer;

            /**
             * Decodes a SessionTerminalAction message from the specified reader or buffer.
             * @param reader Reader or buffer to decode from
             * @param [length] Message length if known beforehand
             * @returns SessionTerminalAction
             * @throws {Error} If the payload is not a reader or valid buffer
             * @throws {$protobuf.util.ProtocolError} If required fields are missing
             */
            public static decode(reader: ($protobuf.Reader|Uint8Array), length?: number): muster.app.SessionTerminalAction;

            /**
             * Gets the default type url for SessionTerminalAction
             * @param [typeUrlPrefix] your custom typeUrlPrefix(default "type.googleapis.com")
             * @returns The default type url
             */
            public static getTypeUrl(typeUrlPrefix?: string): string;
        }

        namespace SessionTerminalAction {

            /** Action enum. */
            enum Action {
                START = 0,
                END = 1,
                RESTART = 2,
                DETACH = 3
            }
        }

        /** Properties of a SessionTerminalView. */
        interface ISessionTerminalView {

            /** SessionTerminalView available */
            available?: (boolean|null);

            /** SessionTerminalView cwd */
            cwd?: (string|null);

            /** SessionTerminalView busy */
            busy?: (boolean|null);

            /** SessionTerminalView error */
            error?: (string|null);

            /** SessionTerminalView attached */
            attached?: (boolean|null);

            /** SessionTerminalView canEnd */
            canEnd?: (boolean|null);

            /** SessionTerminalView canRestart */
            canRestart?: (boolean|null);
        }

        /** Represents a SessionTerminalView. */
        class SessionTerminalView implements ISessionTerminalView {

            /**
             * Constructs a new SessionTerminalView.
             * @param [properties] Properties to set
             */
            constructor(properties?: muster.app.ISessionTerminalView);

            /** SessionTerminalView available. */
            public available: boolean;

            /** SessionTerminalView cwd. */
            public cwd: string;

            /** SessionTerminalView busy. */
            public busy: boolean;

            /** SessionTerminalView error. */
            public error: string;

            /** SessionTerminalView attached. */
            public attached: boolean;

            /** SessionTerminalView canEnd. */
            public canEnd: boolean;

            /** SessionTerminalView canRestart. */
            public canRestart: boolean;

            /**
             * Creates a new SessionTerminalView instance using the specified properties.
             * @param [properties] Properties to set
             * @returns SessionTerminalView instance
             */
            public static create(properties?: muster.app.ISessionTerminalView): muster.app.SessionTerminalView;

            /**
             * Encodes the specified SessionTerminalView message. Does not implicitly {@link muster.app.SessionTerminalView.verify|verify} messages.
             * @param message SessionTerminalView message or plain object to encode
             * @param [writer] Writer to encode to
             * @returns Writer
             */
            public static encode(message: muster.app.ISessionTerminalView, writer?: $protobuf.Writer): $protobuf.Writer;

            /**
             * Decodes a SessionTerminalView message from the specified reader or buffer.
             * @param reader Reader or buffer to decode from
             * @param [length] Message length if known beforehand
             * @returns SessionTerminalView
             * @throws {Error} If the payload is not a reader or valid buffer
             * @throws {$protobuf.util.ProtocolError} If required fields are missing
             */
            public static decode(reader: ($protobuf.Reader|Uint8Array), length?: number): muster.app.SessionTerminalView;

            /**
             * Gets the default type url for SessionTerminalView
             * @param [typeUrlPrefix] your custom typeUrlPrefix(default "type.googleapis.com")
             * @returns The default type url
             */
            public static getTypeUrl(typeUrlPrefix?: string): string;
        }

        /** Properties of a MessagePart. */
        interface IMessagePart {

            /** MessagePart kind */
            kind?: (string|null);

            /** MessagePart text */
            text?: (string|null);

            /** MessagePart language */
            language?: (string|null);

            /** MessagePart commandId */
            commandId?: (string|null);
        }

        /** Represents a MessagePart. */
        class MessagePart implements IMessagePart {

            /**
             * Constructs a new MessagePart.
             * @param [properties] Properties to set
             */
            constructor(properties?: muster.app.IMessagePart);

            /** MessagePart kind. */
            public kind: string;

            /** MessagePart text. */
            public text: string;

            /** MessagePart language. */
            public language: string;

            /** MessagePart commandId. */
            public commandId: string;

            /**
             * Creates a new MessagePart instance using the specified properties.
             * @param [properties] Properties to set
             * @returns MessagePart instance
             */
            public static create(properties?: muster.app.IMessagePart): muster.app.MessagePart;

            /**
             * Encodes the specified MessagePart message. Does not implicitly {@link muster.app.MessagePart.verify|verify} messages.
             * @param message MessagePart message or plain object to encode
             * @param [writer] Writer to encode to
             * @returns Writer
             */
            public static encode(message: muster.app.IMessagePart, writer?: $protobuf.Writer): $protobuf.Writer;

            /**
             * Decodes a MessagePart message from the specified reader or buffer.
             * @param reader Reader or buffer to decode from
             * @param [length] Message length if known beforehand
             * @returns MessagePart
             * @throws {Error} If the payload is not a reader or valid buffer
             * @throws {$protobuf.util.ProtocolError} If required fields are missing
             */
            public static decode(reader: ($protobuf.Reader|Uint8Array), length?: number): muster.app.MessagePart;

            /**
             * Gets the default type url for MessagePart
             * @param [typeUrlPrefix] your custom typeUrlPrefix(default "type.googleapis.com")
             * @returns The default type url
             */
            public static getTypeUrl(typeUrlPrefix?: string): string;
        }

        /** Properties of a CodeAction. */
        interface ICodeAction {

            /** CodeAction action */
            action?: (muster.app.CodeAction.Action|null);

            /** CodeAction id */
            id?: (string|null);

            /** CodeAction autoReturn */
            autoReturn?: (boolean|null);
        }

        /** Represents a CodeAction. */
        class CodeAction implements ICodeAction {

            /**
             * Constructs a new CodeAction.
             * @param [properties] Properties to set
             */
            constructor(properties?: muster.app.ICodeAction);

            /** CodeAction action. */
            public action: muster.app.CodeAction.Action;

            /** CodeAction id. */
            public id: string;

            /** CodeAction autoReturn. */
            public autoReturn: boolean;

            /**
             * Creates a new CodeAction instance using the specified properties.
             * @param [properties] Properties to set
             * @returns CodeAction instance
             */
            public static create(properties?: muster.app.ICodeAction): muster.app.CodeAction;

            /**
             * Encodes the specified CodeAction message. Does not implicitly {@link muster.app.CodeAction.verify|verify} messages.
             * @param message CodeAction message or plain object to encode
             * @param [writer] Writer to encode to
             * @returns Writer
             */
            public static encode(message: muster.app.ICodeAction, writer?: $protobuf.Writer): $protobuf.Writer;

            /**
             * Decodes a CodeAction message from the specified reader or buffer.
             * @param reader Reader or buffer to decode from
             * @param [length] Message length if known beforehand
             * @returns CodeAction
             * @throws {Error} If the payload is not a reader or valid buffer
             * @throws {$protobuf.util.ProtocolError} If required fields are missing
             */
            public static decode(reader: ($protobuf.Reader|Uint8Array), length?: number): muster.app.CodeAction;

            /**
             * Gets the default type url for CodeAction
             * @param [typeUrlPrefix] your custom typeUrlPrefix(default "type.googleapis.com")
             * @returns The default type url
             */
            public static getTypeUrl(typeUrlPrefix?: string): string;
        }

        namespace CodeAction {

            /** Action enum. */
            enum Action {
                PREVIEW = 0,
                RUN = 1,
                DISMISS = 2,
                RETURN = 3,
                REFRESH = 4
            }
        }

        /** Properties of a CodePreview. */
        interface ICodePreview {

            /** CodePreview id */
            id?: (string|null);

            /** CodePreview code */
            code?: (string|null);

            /** CodePreview language */
            language?: (string|null);

            /** CodePreview cwd */
            cwd?: (string|null);

            /** CodePreview deviceName */
            deviceName?: (string|null);
        }

        /** Represents a CodePreview. */
        class CodePreview implements ICodePreview {

            /**
             * Constructs a new CodePreview.
             * @param [properties] Properties to set
             */
            constructor(properties?: muster.app.ICodePreview);

            /** CodePreview id. */
            public id: string;

            /** CodePreview code. */
            public code: string;

            /** CodePreview language. */
            public language: string;

            /** CodePreview cwd. */
            public cwd: string;

            /** CodePreview deviceName. */
            public deviceName: string;

            /**
             * Creates a new CodePreview instance using the specified properties.
             * @param [properties] Properties to set
             * @returns CodePreview instance
             */
            public static create(properties?: muster.app.ICodePreview): muster.app.CodePreview;

            /**
             * Encodes the specified CodePreview message. Does not implicitly {@link muster.app.CodePreview.verify|verify} messages.
             * @param message CodePreview message or plain object to encode
             * @param [writer] Writer to encode to
             * @returns Writer
             */
            public static encode(message: muster.app.ICodePreview, writer?: $protobuf.Writer): $protobuf.Writer;

            /**
             * Decodes a CodePreview message from the specified reader or buffer.
             * @param reader Reader or buffer to decode from
             * @param [length] Message length if known beforehand
             * @returns CodePreview
             * @throws {Error} If the payload is not a reader or valid buffer
             * @throws {$protobuf.util.ProtocolError} If required fields are missing
             */
            public static decode(reader: ($protobuf.Reader|Uint8Array), length?: number): muster.app.CodePreview;

            /**
             * Gets the default type url for CodePreview
             * @param [typeUrlPrefix] your custom typeUrlPrefix(default "type.googleapis.com")
             * @returns The default type url
             */
            public static getTypeUrl(typeUrlPrefix?: string): string;
        }

        /** Properties of a CodeRunView. */
        interface ICodeRunView {

            /** CodeRunView run */
            run?: (muster.v1.ITerminalRun|null);

            /** CodeRunView delivery */
            delivery?: (string|null);

            /** CodeRunView error */
            error?: (string|null);

            /** CodeRunView canReturn */
            canReturn?: (boolean|null);
        }

        /** Represents a CodeRunView. */
        class CodeRunView implements ICodeRunView {

            /**
             * Constructs a new CodeRunView.
             * @param [properties] Properties to set
             */
            constructor(properties?: muster.app.ICodeRunView);

            /** CodeRunView run. */
            public run?: (muster.v1.ITerminalRun|null);

            /** CodeRunView delivery. */
            public delivery: string;

            /** CodeRunView error. */
            public error: string;

            /** CodeRunView canReturn. */
            public canReturn: boolean;

            /**
             * Creates a new CodeRunView instance using the specified properties.
             * @param [properties] Properties to set
             * @returns CodeRunView instance
             */
            public static create(properties?: muster.app.ICodeRunView): muster.app.CodeRunView;

            /**
             * Encodes the specified CodeRunView message. Does not implicitly {@link muster.app.CodeRunView.verify|verify} messages.
             * @param message CodeRunView message or plain object to encode
             * @param [writer] Writer to encode to
             * @returns Writer
             */
            public static encode(message: muster.app.ICodeRunView, writer?: $protobuf.Writer): $protobuf.Writer;

            /**
             * Decodes a CodeRunView message from the specified reader or buffer.
             * @param reader Reader or buffer to decode from
             * @param [length] Message length if known beforehand
             * @returns CodeRunView
             * @throws {Error} If the payload is not a reader or valid buffer
             * @throws {$protobuf.util.ProtocolError} If required fields are missing
             */
            public static decode(reader: ($protobuf.Reader|Uint8Array), length?: number): muster.app.CodeRunView;

            /**
             * Gets the default type url for CodeRunView
             * @param [typeUrlPrefix] your custom typeUrlPrefix(default "type.googleapis.com")
             * @returns The default type url
             */
            public static getTypeUrl(typeUrlPrefix?: string): string;
        }

        /** Properties of a PendingAgentSend. */
        interface IPendingAgentSend {

            /** PendingAgentSend request */
            request?: (muster.v1.IAgentSendRequest|null);

            /** PendingAgentSend draft */
            draft?: (muster.app.IChatDraft|null);

            /** PendingAgentSend draftId */
            draftId?: (string|null);

            /** PendingAgentSend dismissedToken */
            dismissedToken?: (string|null);
        }

        /** Represents a PendingAgentSend. */
        class PendingAgentSend implements IPendingAgentSend {

            /**
             * Constructs a new PendingAgentSend.
             * @param [properties] Properties to set
             */
            constructor(properties?: muster.app.IPendingAgentSend);

            /** PendingAgentSend request. */
            public request?: (muster.v1.IAgentSendRequest|null);

            /** PendingAgentSend draft. */
            public draft?: (muster.app.IChatDraft|null);

            /** PendingAgentSend draftId. */
            public draftId: string;

            /** PendingAgentSend dismissedToken. */
            public dismissedToken: string;

            /**
             * Creates a new PendingAgentSend instance using the specified properties.
             * @param [properties] Properties to set
             * @returns PendingAgentSend instance
             */
            public static create(properties?: muster.app.IPendingAgentSend): muster.app.PendingAgentSend;

            /**
             * Encodes the specified PendingAgentSend message. Does not implicitly {@link muster.app.PendingAgentSend.verify|verify} messages.
             * @param message PendingAgentSend message or plain object to encode
             * @param [writer] Writer to encode to
             * @returns Writer
             */
            public static encode(message: muster.app.IPendingAgentSend, writer?: $protobuf.Writer): $protobuf.Writer;

            /**
             * Decodes a PendingAgentSend message from the specified reader or buffer.
             * @param reader Reader or buffer to decode from
             * @param [length] Message length if known beforehand
             * @returns PendingAgentSend
             * @throws {Error} If the payload is not a reader or valid buffer
             * @throws {$protobuf.util.ProtocolError} If required fields are missing
             */
            public static decode(reader: ($protobuf.Reader|Uint8Array), length?: number): muster.app.PendingAgentSend;

            /**
             * Gets the default type url for PendingAgentSend
             * @param [typeUrlPrefix] your custom typeUrlPrefix(default "type.googleapis.com")
             * @returns The default type url
             */
            public static getTypeUrl(typeUrlPrefix?: string): string;
        }
    }
}
